//! Direct3D 11 für die native Karte und 3D-Ansicht des Tachos: eine Bildfläche (4× Kantenglättung) im Speicher der
//! Grafikkarte, ein paar Shader (wie die ShaderMaterials der Three.js-Fassung) und das Zurücklesen des fertigen
//! Bildes, das dann unter die Uhren des Tachos kommt (Direct2D, `tacho_native`).
//!
//! Absichtlich klein: ein Eckenformat für alles, Zustände (Tiefe, Mischen, Polygon-Versatz) je Zeichenaufruf aus
//! einer festen Auswahl, Shader beim Start einmal übersetzt.

#![allow(clippy::too_many_arguments)]

use std::ffi::c_void;

use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_LINELIST, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT,
    DXGI_FORMAT_R32_UINT, DXGI_SAMPLE_DESC,
};

pub type Result<T> = windows::core::Result<T>;

/// Eine Ecke: Lage, Normale, Farbe (sRGB, Deckkraft), drei Zusatzwerte für die Shader
/// (Fahrbahn: Spurkoordinate, Spuren, Meter · Route: Seite · Leuchten/Schatten: u, v)
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub nor: [f32; 3],
    pub col: [f32; 4],
    pub ext: [f32; 3],
}

/// Welcher Shader eine Fläche färbt
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shade {
    /// Lambert-Licht (Halbkugel + Sonne) mit Eckfarbe oder `Draw::color`
    Lit,
    /// Farbe ohne Licht
    Flat,
    /// Fahrbahn mit Rand- und Leitlinien (bzw. Kartenrand im Kartenmodus)
    Road,
    /// gestrichelte Leitlinien auf Kreuzungsspuren
    CurveMark,
    /// Randlinien an den Außenkanten der Kreuzungen
    EdgeMark,
    /// Route: weiche Füllung mit kräftigem Saum
    Route,
    /// Leuchten um eine Lampe (additiv)
    Glow,
    /// aufgemalter Schatten
    Shadow,
}

/// Tiefe und Mischen
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    /// deckend, schreibt Tiefe
    Opaque,
    /// durchsichtig, liest Tiefe, schreibt sie nicht
    Alpha,
    /// additiv (Leuchten)
    Add,
    /// deckend, ohne Tiefe zu schreiben (Kartenflächen: spätere gewinnt, Straßen liegen darüber)
    Under,
    /// Fläche mit Löchern, Schritt 1: Dreiecksfächer kippen nur die Schablone (gerade/ungerade), zeichnen nichts
    StencilMark,
    /// Schritt 2: Rechteck darüber färbt, wo die Schablone gesetzt ist, und setzt sie zurück
    StencilFill,
}

/// Polygon-Versatz wie in Three.js (Faktor, Einheiten): Stufen von +2 (darunter) bis −2 (darüber)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bias {
    P2,
    P1,
    Zero,
    M1,
    M2,
}

pub struct Mesh {
    vb: ID3D11Buffer,
    ib: Option<ID3D11Buffer>,
    count: u32,
    lines: bool,
}

/// Werte je Bild
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameConst {
    pub view_proj: [[f32; 4]; 4],
    pub view: [[f32; 4]; 4],
    /// Nebel: Anfang, Ende (Meter vor der Kamera), an (1/0), Kartenmodus (1/0)
    pub fog: [f32; 4],
    pub road: [f32; 4],
    pub line: [f32; 4],
    pub edge: [f32; 4],
    /// Karte: Rand der Straßen
    pub casing: [f32; 4],
    pub sky: [f32; 4],
    pub ground: [f32; 4],
    /// Richtung zur Sonne (xyz), Stärke Sonne (w)
    pub sun: [f32; 4],
    /// Halbkugel-Stärke, Nebelfarbe r, g, b
    pub misc: [f32; 4],
}

/// Werte je Zeichenaufruf
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrawConst {
    pub world: [[f32; 4]; 4],
    /// Farbe statt der Eckfarbe, falls w ≥ 0 (sRGB)
    pub color: [f32; 4],
    /// x: Deckkraft-Faktor
    pub params: [f32; 4],
}

impl Default for DrawConst {
    fn default() -> Self {
        DrawConst { world: IDENTITY, color: [0.0, 0.0, 0.0, -1.0], params: [1.0, 0.0, 0.0, 0.0] }
    }
}

pub const IDENTITY: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

const HLSL: &str = r#"
cbuffer Frame : register(b0) {
  float4x4 viewProj; float4x4 view; float4 fog; float4 cRoad; float4 cLine; float4 cEdge; float4 cCasing;
  float4 cSky; float4 cGround; float4 sun; float4 misc;
};
cbuffer Draw : register(b1) { float4x4 world; float4 dColor; float4 dParams; };
struct VSIn { float3 pos : POSITION; float3 nor : NORMAL; float4 col : COLOR; float3 ext : TEXCOORD0; };
struct PSIn { float4 pos : SV_POSITION; float3 nor : NORMAL; float4 col : COLOR; float3 ext : TEXCOORD0; float depth : TEXCOORD1; };
float3 lin(float3 c) { return pow(max(c, 0.0), 2.2); }
float3 srgb(float3 c) { return pow(max(c, 0.0), 1.0 / 2.2); }
PSIn vs(VSIn i) {
  PSIn o;
  // dParams.y: Kanten um so viele Meter seitlich hinausschieben (Kartenrand der Straßen)
  float3 p = i.pos + float3(i.nor.x, 0.0, i.nor.z) * dParams.y;
  float4 w = mul(world, float4(p, 1.0));
  o.pos = mul(viewProj, w);
  o.depth = -mul(view, w).z;
  o.nor = normalize(mul((float3x3)world, i.nor));
  o.col = dColor.w >= 0.0 ? (dParams.z > 0.0 ? lerp(i.col, dColor, dParams.z) : dColor) : i.col;
  o.ext = i.ext;
  return o;
}
float4 finish(float3 linCol, float a, float depth) {
  if (fog.z > 0.5) {
    float f = saturate((depth - fog.x) / max(fog.y - fog.x, 1.0));
    linCol = lerp(linCol, lin(misc.yzw), f);
  }
  return float4(srgb(linCol), a * dParams.x);
}
float lineMask(float u, float center, float hw) {
  float fw = max(fwidth(u), 1e-4);
  return 1.0 - smoothstep(hw - fw, hw + fw, abs(u - center));
}
float4 psLit(PSIn i) : SV_Target {
  float3 n = normalize(i.nor);
  float3 hemi = lerp(lin(cGround.rgb), lin(cSky.rgb), 0.5 * n.y + 0.5) * misc.x;
  float3 light = hemi + max(dot(n, normalize(sun.xyz)), 0.0) * sun.w;
  return finish(lin(i.col.rgb) * light * 0.31830988, i.col.a, i.depth);
}
float4 psFlat(PSIn i) : SV_Target { return finish(lin(i.col.rgb), i.col.a, i.depth); }
float4 psRoad(PSIn i) : SV_Target {
  float lanes = i.ext.y;
  float u = i.ext.x;
  if (fog.w > 0.5) {
    // Karte: Fahrbahn in der Straßenfarbe (den Rand zeichnet ein Durchgang davor, siehe render.rs)
    return finish(lin(cRoad.rgb), 1.0, i.depth);
  }
  float3 col = lin(cRoad.rgb);
  if (lanes > 0.5) {
    float edge = max(lineMask(u, 0.1 / 4.5, 0.1 / 4.5), lineMask(u, lanes - 0.1 / 4.5, 0.1 / 4.5));
    float k = floor(u + 0.5);
    float inner = step(0.5, k) * step(k, lanes - 0.5);
    float d = fmod(i.ext.z, 18.0);
    if (d < 0.0) d += 18.0;
    float fd = max(fwidth(i.ext.z), 1e-3);
    float dash = smoothstep(0.0, fd, d) * (1.0 - smoothstep(6.0 - fd, 6.0, d));
    float dv = lineMask(u, k, 0.075 / 4.5) * inner * dash;
    col = lerp(col, lin(cLine.rgb), dv);
    col = lerp(col, lin(cEdge.rgb), edge);
  }
  return finish(col, 1.0, i.depth);
}
float4 psCurveMark(PSIn i) : SV_Target {
  float u = i.ext.x;
  float d = fmod(i.ext.z, 12.0);
  if (d < 0.0) d += 12.0;
  float fd = max(fwidth(i.ext.z), 1e-3);
  float dash = smoothstep(0.0, fd, d) * (1.0 - smoothstep(4.0 - fd, 4.0, d));
  float a = max(lineMask(u, 0.0, 0.10 / 4.5), lineMask(u, 1.0, 0.10 / 4.5)) * dash * 0.95;
  if (a < 0.01) discard;
  return finish(lin(cLine.rgb), a, i.depth);
}
float4 psEdgeMark(PSIn i) : SV_Target {
  float fw = max(fwidth(i.ext.x), 1e-4);
  float a = 1.0 - smoothstep(0.1667 - fw, 0.1667 + fw, abs(i.ext.x - 0.5));
  if (a < 0.01) discard;
  return finish(lin(cEdge.rgb), a, i.depth);
}
float4 psRoute(PSIn i) : SV_Target {
  float s = abs(i.ext.x);
  float fw = max(fwidth(i.ext.x), 1e-4);
  float a;
  if (fog.w > 0.5) {
    // Karte: deckende Linie mit dunklerem Rand
    float rim = smoothstep(0.62 - fw, 0.70 + fw, s);
    float3 c = lerp(lin(i.col.rgb), lin(i.col.rgb) * 0.55, rim);
    a = 1.0 - smoothstep(1.0 - fw * 1.5, 1.0, s);
    return finish(c, a, i.depth);
  }
  float fill = 0.30 * (1.0 - smoothstep(0.55, 1.0, s));
  float rimA = smoothstep(0.80 - fw, 0.86, s) * (1.0 - smoothstep(1.0 - fw * 1.5, 1.0, s)) * 0.85;
  a = max(fill, rimA);
  return finish(lin(i.col.rgb), a, i.depth);
}
float4 psGlow(PSIn i) : SV_Target {
  float r = length(i.ext.xy);
  float a = r < 0.25 ? lerp(1.0, 0.55, r / 0.25) : 0.55 * (1.0 - saturate((r - 0.25) / 0.75));
  float3 c = lin(i.col.rgb) * a * i.col.a * dParams.x;
  if (fog.z > 0.5) c *= 1.0 - saturate((i.depth - fog.x) / max(fog.y - fog.x, 1.0));
  return float4(srgb(c), 1.0);
}
float4 psShadow(PSIn i) : SV_Target {
  float r = length(i.ext.xy);
  float a = 1.0 - smoothstep(0.125, 1.0, r);
  return finish(float3(0, 0, 0), a * i.col.a, i.depth);
}
"#;

fn compile(entry: &str, target: &str) -> Result<ID3DBlob> {
    let entry = std::ffi::CString::new(entry).unwrap();
    let target = std::ffi::CString::new(target).unwrap();
    let mut code = None;
    let mut errors = None;
    // SAFETY: Quelltext und Namen leben bis zum Ende des Aufrufs
    let r = unsafe {
        D3DCompile(
            HLSL.as_ptr() as *const c_void,
            HLSL.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr() as _),
            PCSTR(target.as_ptr() as _),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = r {
        if let Some(err) = errors {
            // SAFETY: der Fehlerpuffer ist Text der angegebenen Länge
            let msg = unsafe { String::from_utf8_lossy(std::slice::from_raw_parts(err.GetBufferPointer() as *const u8, err.GetBufferSize())).to_string() };
            crate::log!("[3D] Shader {entry:?}: {msg}");
        }
        return Err(e);
    }
    code.ok_or_else(windows::core::Error::empty)
}

fn blob(b: &ID3DBlob) -> &[u8] {
    // SAFETY: der Blob gehört dem Aufrufer und lebt länger als der Ausschnitt
    unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }
}

pub struct Gpu {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    layout: ID3D11InputLayout,
    vs: ID3D11VertexShader,
    ps: [ID3D11PixelShader; 8],
    cb_frame: ID3D11Buffer,
    cb_draw: ID3D11Buffer,
    depth_states: [ID3D11DepthStencilState; 5],
    blend_states: [ID3D11BlendState; 4],
    raster: [ID3D11RasterizerState; 5],
    target: Option<Target>,
    /// Zuletzt gelesene Pixel (BGRA, oberste Zeile zuerst)
    pixels: Vec<u8>,
    pub adapter: &'static str,
}

struct Target {
    w: u32,
    h: u32,
    color: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    dsv: ID3D11DepthStencilView,
    resolved: Option<ID3D11Texture2D>,
    staging: ID3D11Texture2D,
}

impl Gpu {
    pub fn new() -> Result<Gpu> {
        // SAFETY: Direct3D-Aufrufe mit lokalen Beschreibungen
        unsafe {
            let (mut device, mut ctx) = (None, None);
            let mut adapter = "hardware";
            if D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).is_err() {
                // ohne Grafikkarte (Tests auf einem Server): Software
                adapter = "warp";
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            }
            let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
            let ctx: ID3D11DeviceContext = ctx.ok_or_else(windows::core::Error::empty)?;

            let vs_blob = compile("vs", "vs_5_0")?;
            let mut vs = None;
            device.CreateVertexShader(blob(&vs_blob), None, Some(&mut vs))?;
            let mut ps_list = Vec::new();
            for name in ["psLit", "psFlat", "psRoad", "psCurveMark", "psEdgeMark", "psRoute", "psGlow", "psShadow"] {
                let b = compile(name, "ps_5_0")?;
                let mut ps = None;
                device.CreatePixelShader(blob(&b), None, Some(&mut ps))?;
                ps_list.push(ps.ok_or_else(windows::core::Error::empty)?);
            }
            let elem = |name: &'static [u8], fmt: DXGI_FORMAT, off: u32| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr()),
                SemanticIndex: 0,
                Format: fmt,
                InputSlot: 0,
                AlignedByteOffset: off,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                InstanceDataStepRate: 0,
            };
            let elems = [
                elem(b"POSITION\0", DXGI_FORMAT_R32G32B32_FLOAT, 0),
                elem(b"NORMAL\0", DXGI_FORMAT_R32G32B32_FLOAT, 12),
                elem(b"COLOR\0", DXGI_FORMAT_R32G32B32A32_FLOAT, 24),
                elem(b"TEXCOORD\0", DXGI_FORMAT_R32G32B32_FLOAT, 40),
            ];
            let mut layout = None;
            device.CreateInputLayout(&elems, blob(&vs_blob), Some(&mut layout))?;

            let cb = |size: usize| -> Result<ID3D11Buffer> {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: size.div_ceil(16) as u32 * 16,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                };
                let mut b = None;
                device.CreateBuffer(&desc, None, Some(&mut b))?;
                b.ok_or_else(windows::core::Error::empty)
            };
            let cb_frame = cb(std::mem::size_of::<FrameConst>())?;
            let cb_draw = cb(std::mem::size_of::<DrawConst>())?;

            let depth = |write: bool, test: bool| -> Result<ID3D11DepthStencilState> {
                let desc = D3D11_DEPTH_STENCIL_DESC {
                    DepthEnable: test.into(),
                    DepthWriteMask: if write { D3D11_DEPTH_WRITE_MASK_ALL } else { D3D11_DEPTH_WRITE_MASK_ZERO },
                    DepthFunc: D3D11_COMPARISON_LESS_EQUAL,
                    ..Default::default()
                };
                let mut s = None;
                device.CreateDepthStencilState(&desc, Some(&mut s))?;
                s.ok_or_else(windows::core::Error::empty)
            };
            let stencil = |func: D3D11_COMPARISON_FUNC, op: D3D11_STENCIL_OP| -> Result<ID3D11DepthStencilState> {
                let face = D3D11_DEPTH_STENCILOP_DESC { StencilFailOp: D3D11_STENCIL_OP_KEEP, StencilDepthFailOp: D3D11_STENCIL_OP_KEEP, StencilPassOp: op, StencilFunc: func };
                let desc = D3D11_DEPTH_STENCIL_DESC {
                    DepthEnable: false.into(),
                    DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO,
                    DepthFunc: D3D11_COMPARISON_ALWAYS,
                    StencilEnable: true.into(),
                    StencilReadMask: 0xff,
                    StencilWriteMask: 0xff,
                    FrontFace: face,
                    BackFace: face,
                };
                let mut s = None;
                device.CreateDepthStencilState(&desc, Some(&mut s))?;
                s.ok_or_else(windows::core::Error::empty)
            };
            let depth_states = [
                depth(true, true)?,
                depth(false, true)?,
                depth(false, false)?,
                stencil(D3D11_COMPARISON_ALWAYS, D3D11_STENCIL_OP_INVERT)?,
                stencil(D3D11_COMPARISON_NOT_EQUAL, D3D11_STENCIL_OP_ZERO)?,
            ];

            let blend = |on: bool, add: bool| -> Result<ID3D11BlendState> {
                let mut desc = D3D11_BLEND_DESC::default();
                desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                    BlendEnable: on.into(),
                    SrcBlend: if add { D3D11_BLEND_ONE } else { D3D11_BLEND_SRC_ALPHA },
                    DestBlend: if add { D3D11_BLEND_ONE } else { D3D11_BLEND_INV_SRC_ALPHA },
                    BlendOp: D3D11_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D11_BLEND_ONE,
                    DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                    BlendOpAlpha: D3D11_BLEND_OP_ADD,
                    // Alpha mitschreiben (Deckkraft = a + Ziel · (1 − a)): die Overlay-Karte hat einen durchsichtigen
                    // Untergrund; auf deckendem Grund bleibt Alpha 1
                    RenderTargetWriteMask: 0x0f,
                };
                if !on && add {
                    // nur Schablone: keine Farbe schreiben
                    desc.RenderTarget[0].RenderTargetWriteMask = 0;
                }
                let mut s = None;
                device.CreateBlendState(&desc, Some(&mut s))?;
                s.ok_or_else(windows::core::Error::empty)
            };
            let blend_states = [blend(false, false)?, blend(true, false)?, blend(true, true)?, blend(false, true)?];

            let raster = |factor: f32, units: i32| -> Result<ID3D11RasterizerState> {
                let desc = D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthBias: units * 8,
                    SlopeScaledDepthBias: factor,
                    DepthClipEnable: true.into(),
                    MultisampleEnable: true.into(),
                    AntialiasedLineEnable: true.into(),
                    ..Default::default()
                };
                let mut s = None;
                device.CreateRasterizerState(&desc, Some(&mut s))?;
                s.ok_or_else(windows::core::Error::empty)
            };
            let raster = [raster(2.0, 2)?, raster(1.0, 1)?, raster(0.0, 0)?, raster(-1.0, -2)?, raster(-2.0, -4)?];

            let ps: [ID3D11PixelShader; 8] = ps_list.try_into().map_err(|_| windows::core::Error::empty())?;
            Ok(Gpu {
                device,
                ctx,
                layout: layout.ok_or_else(windows::core::Error::empty)?,
                vs: vs.ok_or_else(windows::core::Error::empty)?,
                ps,
                cb_frame,
                cb_draw,
                depth_states,
                blend_states,
                raster,
                target: None,
                pixels: Vec::new(),
                adapter,
            })
        }
    }

    pub fn mesh(&self, verts: &[Vertex], idx: &[u32]) -> Option<Mesh> {
        self.mesh_ex(verts, idx, false)
    }

    pub fn lines(&self, verts: &[Vertex]) -> Option<Mesh> {
        self.mesh_ex(verts, &[], true)
    }

    fn mesh_ex(&self, verts: &[Vertex], idx: &[u32], lines: bool) -> Option<Mesh> {
        if verts.is_empty() {
            return None;
        }
        // SAFETY: Puffer aus lokalen Daten, die beim Anlegen kopiert werden
        unsafe {
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of_val(verts) as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                ..Default::default()
            };
            let data = D3D11_SUBRESOURCE_DATA { pSysMem: verts.as_ptr() as *const c_void, ..Default::default() };
            let mut vb = None;
            self.device.CreateBuffer(&desc, Some(&data), Some(&mut vb)).ok()?;
            let ib = if idx.is_empty() {
                None
            } else {
                let desc = D3D11_BUFFER_DESC {
                    ByteWidth: std::mem::size_of_val(idx) as u32,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
                    ..Default::default()
                };
                let data = D3D11_SUBRESOURCE_DATA { pSysMem: idx.as_ptr() as *const c_void, ..Default::default() };
                let mut ib = None;
                self.device.CreateBuffer(&desc, Some(&data), Some(&mut ib)).ok()?;
                ib
            };
            Some(Mesh { vb: vb?, count: if idx.is_empty() { verts.len() as u32 } else { idx.len() as u32 }, ib, lines })
        }
    }

    fn ensure_target(&mut self, w: u32, h: u32) -> Result<()> {
        if self.target.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return Ok(());
        }
        self.target = None;
        // SAFETY: Texturen mit lokalen Beschreibungen
        unsafe {
            // 2× MSAA statt 4×: halbiert GPU-Füllrate und MSAA-VRAM bei sauberer Kantenglättung
            let samples = if self.device.CheckMultisampleQualityLevels(DXGI_FORMAT_B8G8R8A8_UNORM, 2).is_ok_and(|q| q > 0) { 2 } else { 1 };
            let tex = |fmt: DXGI_FORMAT, bind: u32, samples: u32, usage: D3D11_USAGE, cpu: u32| -> Result<ID3D11Texture2D> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: fmt,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 },
                    Usage: usage,
                    BindFlags: bind,
                    CPUAccessFlags: cpu,
                    MiscFlags: 0,
                };
                let mut t = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut t))?;
                t.ok_or_else(windows::core::Error::empty)
            };
            let color = tex(DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET.0 as u32, samples, D3D11_USAGE_DEFAULT, 0)?;
            let depth = tex(DXGI_FORMAT_D24_UNORM_S8_UINT, D3D11_BIND_DEPTH_STENCIL.0 as u32, samples, D3D11_USAGE_DEFAULT, 0)?;
            let resolved = if samples > 1 { Some(tex(DXGI_FORMAT_B8G8R8A8_UNORM, 0, 1, D3D11_USAGE_DEFAULT, 0)?) } else { None };
            let staging = tex(DXGI_FORMAT_B8G8R8A8_UNORM, 0, 1, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32)?;
            let mut rtv = None;
            self.device.CreateRenderTargetView(&color, None, Some(&mut rtv))?;
            let mut dsv = None;
            self.device.CreateDepthStencilView(&depth, None, Some(&mut dsv))?;
            self.target = Some(Target {
                w,
                h,
                color,
                rtv: rtv.ok_or_else(windows::core::Error::empty)?,
                dsv: dsv.ok_or_else(windows::core::Error::empty)?,
                resolved,
                staging,
            });
        }
        Ok(())
    }

    /// Ein Bild beginnen: Fläche leeren (`clear` sRGB) und die Werte des Bildes setzen
    pub fn begin(&mut self, w: u32, h: u32, clear: [f32; 4], frame: &FrameConst) -> Result<()> {
        self.ensure_target(w, h)?;
        let t = self.target.as_ref().expect("eben angelegt");
        // SAFETY: Zustände und Puffer dieses Geräts
        unsafe {
            self.ctx.ClearRenderTargetView(&t.rtv, &clear);
            self.ctx.ClearDepthStencilView(&t.dsv, (D3D11_CLEAR_DEPTH.0 | D3D11_CLEAR_STENCIL.0) as u32, 1.0, 0);
            self.ctx.OMSetRenderTargets(Some(&[Some(t.rtv.clone())]), &t.dsv);
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: w as f32, Height: h as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            self.ctx.RSSetViewports(Some(&[vp]));
            self.ctx.IASetInputLayout(&self.layout);
            self.ctx.VSSetShader(&self.vs, None);
            self.ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb_frame.clone()), Some(self.cb_draw.clone())]));
            self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb_frame.clone()), Some(self.cb_draw.clone())]));
            self.write(&self.cb_frame, frame);
        }
        Ok(())
    }

    fn write<T: Copy>(&self, buf: &ID3D11Buffer, value: &T) {
        // SAFETY: der Puffer ist mindestens so groß wie T (beim Anlegen so bemessen)
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if self.ctx.Map(buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(value as *const T as *const u8, m.pData as *mut u8, std::mem::size_of::<T>());
                self.ctx.Unmap(buf, 0);
            }
        }
    }

    pub fn draw(&self, mesh: &Mesh, shade: Shade, blend: Blend, bias: Bias, draw: &DrawConst) {
        self.draw_range(mesh, shade, blend, bias, draw, 0, mesh.count);
    }

    /// Nur einen Teil zeichnen (Route: der Ausschnitt ab unserer Lage)
    pub fn draw_range(&self, mesh: &Mesh, shade: Shade, blend: Blend, bias: Bias, draw: &DrawConst, start: u32, count: u32) {
        let count = count.min(mesh.count.saturating_sub(start));
        if count == 0 {
            return;
        }
        let ps = &self.ps[match shade {
            Shade::Lit => 0,
            Shade::Flat => 1,
            Shade::Road => 2,
            Shade::CurveMark => 3,
            Shade::EdgeMark => 4,
            Shade::Route => 5,
            Shade::Glow => 6,
            Shade::Shadow => 7,
        }];
        let (depth, blend_state) = match blend {
            Blend::Opaque => (0, 0),
            Blend::Alpha => (1, 1),
            Blend::Add => (1, 2),
            Blend::Under => (1, 0),
            Blend::StencilMark => (3, 3),
            Blend::StencilFill => (4, 0),
        };
        let raster = match bias {
            Bias::P2 => 0,
            Bias::P1 => 1,
            Bias::Zero => 2,
            Bias::M1 => 3,
            Bias::M2 => 4,
        };
        self.write(&self.cb_draw, draw);
        // SAFETY: Puffer und Zustände dieses Geräts
        unsafe {
            self.ctx.PSSetShader(ps, None);
            self.ctx.OMSetDepthStencilState(&self.depth_states[depth], 0);
            self.ctx.OMSetBlendState(&self.blend_states[blend_state], None, 0xffff_ffff);
            self.ctx.RSSetState(&self.raster[raster]);
            let stride = std::mem::size_of::<Vertex>() as u32;
            let offset = 0u32;
            self.ctx.IASetVertexBuffers(0, 1, Some(&Some(mesh.vb.clone())), Some(&stride), Some(&offset));
            self.ctx.IASetPrimitiveTopology(if mesh.lines { D3D11_PRIMITIVE_TOPOLOGY_LINELIST } else { D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST });
            match &mesh.ib {
                Some(ib) => {
                    self.ctx.IASetIndexBuffer(ib, DXGI_FORMAT_R32_UINT, 0);
                    self.ctx.DrawIndexed(count, start, 0);
                }
                None => self.ctx.Draw(count, start),
            }
        }
    }

    /// Bild fertigstellen und zurücklesen: BGRA, oberste Zeile zuerst, Breite × Höhe × 4
    pub fn finish(&mut self) -> Option<&[u8]> {
        let t = self.target.as_ref()?;
        // SAFETY: Texturen dieses Geräts; die Staging-Textur wird nur hier gelesen
        unsafe {
            let src: ID3D11Resource = match &t.resolved {
                Some(r) => {
                    self.ctx.ResolveSubresource(r, 0, &t.color, 0, DXGI_FORMAT_B8G8R8A8_UNORM);
                    r.cast().ok()?
                }
                None => t.color.cast().ok()?,
            };
            self.ctx.CopyResource(&t.staging, &src);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&t.staging, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let row = (t.w * 4) as usize;
            self.pixels.resize(row * t.h as usize, 0);
            for y in 0..t.h as usize {
                let from = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row);
                self.pixels[y * row..(y + 1) * row].copy_from_slice(from);
            }
            self.ctx.Unmap(&t.staging, 0);
        }
        Some(&self.pixels)
    }
}
