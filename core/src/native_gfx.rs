//! Gemeinsame Zeichen-Grundlage für das native Overlay (`overlay_native`) und den nativen Tacho (`truckplay::tacho_native`).
//!
//! Zeichnen ohne WebView: Direct2D (Software-Renderer, damit dem Spiel keine GPU-Zeit fehlt) in eine 32-Bit-DIB,
//! die per UpdateLayeredWindow mit Pro-Pixel-Alpha auf ein klickdurchlässiges Fenster kommt. Schrift über
//! DirectWrite mit den mitgelieferten Schriften des Showroom-Designs (Barlow, Barlow Condensed, JetBrains Mono).
//!
//! Alles lebt auf dem Thread, der zeichnet (Overlay- bzw. Tacho-Thread); Direct2D-Ressourcen gehören zu ihrem
//! Render-Target. Schriften zusätzlich für den Tacho: Inter Tight, Roboto Condensed.

// Zeichen-APIs nehmen viele Maße (x, y, w, h, Farbe …) – wie Direct2D selbst
#![allow(clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_CUSTOM, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontCollection1, IDWriteTextFormat, IDWriteTextLayout,
    IDWriteTextLayout1, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_LINE_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, ShowWindow, UpdateLayeredWindow, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows_numerics::{Matrix3x2, Vector2};

// ── Farben ───────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
    }
    pub fn alpha(self, a: f32) -> Color {
        Color { a: self.a * a, ..self }
    }
    /// "#rrggbb" (sonst None)
    pub fn hex(s: &str) -> Option<Color> {
        let h = s.trim().trim_start_matches('#');
        let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
        if h.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(&h, 16).ok()?;
        Some(Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

// ── Schrift ──────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Barlow,
    Condensed,
    Mono,
    /// Segoe UI (Symbole, Emojis über die Schriftersetzung von Windows)
    Ui,
    /// Tacho-Designs GT, Zeiger, Ziffer
    Inter,
    /// Tacho-Design Fahrerhaus
    RobotoCond,
}

impl Family {
    fn name(self) -> PCWSTR {
        match self {
            Family::Barlow => w!("Barlow"),
            Family::Condensed => w!("Barlow Condensed"),
            Family::Mono => w!("JetBrains Mono"),
            Family::Ui => w!("Segoe UI"),
            Family::Inter => w!("Inter Tight"),
            Family::RobotoCond => w!("Roboto Condensed"),
        }
    }
}

static FONT_FILES: &[&[u8]] = &[
    include_bytes!("../fonts/Barlow-Regular.ttf"),
    include_bytes!("../fonts/Barlow-Medium.ttf"),
    include_bytes!("../fonts/Barlow-SemiBold.ttf"),
    include_bytes!("../fonts/Barlow-Bold.ttf"),
    include_bytes!("../fonts/BarlowCondensed-Light.ttf"),
    include_bytes!("../fonts/BarlowCondensed-Regular.ttf"),
    include_bytes!("../fonts/BarlowCondensed-Medium.ttf"),
    include_bytes!("../fonts/JetBrainsMono-Variable.ttf"),
    include_bytes!("../fonts/InterTight-Variable.ttf"),
    include_bytes!("../fonts/RobotoCondensed-Variable.ttf"),
];

#[derive(Clone, Copy, Debug)]
pub struct Font {
    pub family: Family,
    pub weight: u16,
    pub size: f32,
    /// Zeichenabstand in em (CSS letter-spacing)
    pub tracking: f32,
    pub upper: bool,
}

impl Font {
    pub const fn new(family: Family, weight: u16, size: f32) -> Font {
        Font { family, weight, size, tracking: 0.0, upper: false }
    }
    pub const fn tracked(self, em: f32) -> Font {
        Font { tracking: em, ..self }
    }
    pub const fn upper(self) -> Font {
        Font { upper: true, ..self }
    }
    pub fn sized(self, size: f32) -> Font {
        Font { size, ..self }
    }
}

pub struct Gfx {
    pub d2d: ID2D1Factory,
    dw: IDWriteFactory5,
    fonts: Option<IDWriteFontCollection1>,
    formats: RefCell<HashMap<(Family, u16, u32), IDWriteTextFormat>>,
    /// Gesetzte Texte der letzten Bilder (Tacho/Overlay zeichnen 30-mal pro Sekunde dieselben Beschriftungen)
    layouts: RefCell<HashMap<LayoutKey, Text>>,
    class: PCWSTR,
}

impl Gfx {
    pub fn new() -> windows::core::Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = Self::load_fonts(&dw).map_err(|e| crate::log!("🖼️ Overlay: Schriften nicht geladen: {e}")).ok();
            let class = w!("ClusterNativeGfx");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: GetModuleHandleW(None)?.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            Ok(Gfx { d2d, dw, fonts, formats: RefCell::new(HashMap::new()), layouts: RefCell::new(HashMap::new()), class })
        }
    }

    unsafe fn load_fonts(dw: &IDWriteFactory5) -> windows::core::Result<IDWriteFontCollection1> {
        unsafe {
            let loader = dw.CreateInMemoryFontFileLoader()?;
            dw.RegisterFontFileLoader(&loader)?;
            let builder = dw.CreateFontSetBuilder()?;
            for data in FONT_FILES {
                // Die Daten sind statisch: kein Besitzer nötig, DirectWrite liest direkt daraus
                let file = loader.CreateInMemoryFontFileReference(dw, data.as_ptr() as _, data.len() as u32, None)?;
                builder.AddFontFile(&file)?;
            }
            let set = builder.CreateFontSet()?;
            dw.CreateFontCollectionFromFontSet(&set)
        }
    }

    fn format(&self, f: &Font) -> windows::core::Result<IDWriteTextFormat> {
        let key = (f.family, f.weight, f.size.to_bits());
        if let Some(fmt) = self.formats.borrow().get(&key) {
            return Ok(fmt.clone());
        }
        let fmt = unsafe {
            let coll: Option<IDWriteFontCollection> =
                if f.family == Family::Ui { None } else { self.fonts.as_ref().and_then(|c| c.cast().ok()) };
            self.dw.CreateTextFormat(
                f.family.name(),
                coll.as_ref(),
                DWRITE_FONT_WEIGHT(f.weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                f.size,
                w!("de-DE"),
            )?
        };
        self.formats.borrow_mut().insert(key, fmt.clone());
        Ok(fmt)
    }

    /// Text gesetzt (ohne Umbruch; `max_w` > 0 kürzt mit „…“; `lines` > 1 bricht um und kürzt danach)
    pub fn layout(&self, text: &str, f: &Font, max_w: f32, lines: u32) -> Option<Text> {
        let key = LayoutKey {
            text: text.to_string(),
            family: f.family,
            weight: f.weight,
            size: f.size.to_bits(),
            tracking: f.tracking.to_bits(),
            upper: f.upper,
            max_w: max_w.to_bits(),
            lines,
        };
        if let Some(t) = self.layouts.borrow().get(&key) {
            return Some(t.clone());
        }
        let t = self.layout_uncached(text, f, max_w, lines)?;
        let mut cache = self.layouts.borrow_mut();
        if cache.len() > 800 {
            cache.clear();
        }
        cache.insert(key, t.clone());
        Some(t)
    }

    fn layout_uncached(&self, text: &str, f: &Font, max_w: f32, lines: u32) -> Option<Text> {
        let s: String = if f.upper { text.to_uppercase() } else { text.to_string() };
        let wide: Vec<u16> = s.encode_utf16().collect();
        let fmt = self.format(f).ok()?;
        unsafe {
            let limit = if max_w > 0.0 { max_w } else { 100_000.0 };
            let layout: IDWriteTextLayout = self.dw.CreateTextLayout(&wide, &fmt, limit, 10_000.0).ok()?;
            let range = DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 };
            if f.tracking != 0.0 {
                if let Ok(l1) = layout.cast::<IDWriteTextLayout1>() {
                    let _ = l1.SetCharacterSpacing(0.0, f.tracking * f.size, 0.0, range);
                }
            }
            let _ = layout.SetWordWrapping(if lines > 1 { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            if lines > 1 {
                // Enge Zeilen wie CSS line-height 1.05 bei mehrzeiligen Titeln
                let spacing = f.size * 1.05;
                let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, spacing, spacing * 0.82);
            }
            if max_w > 0.0 {
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&fmt) {
                    let _ = layout.SetTrimming(&trim, &sign);
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut m);
            let mut lm = vec![DWRITE_LINE_METRICS::default(); (m.lineCount.max(1)) as usize];
            let mut count = 0u32;
            let _ = layout.GetLineMetrics(Some(&mut lm), &mut count);
            let baseline = lm.first().map(|l| l.baseline).unwrap_or(f.size * 0.8);
            let line_h = lm.first().map(|l| l.height).unwrap_or(f.size * 1.2);
            let shown = (count.max(1)).min(lines.max(1));
            if lines > 1 && count > lines {
                // Auf `lines` Zeilen begrenzen: Höhe kappen, die letzte sichtbare Zeile bekommt „…“
                let _ = layout.SetMaxHeight(line_h * lines as f32);
            }
            let width = if max_w > 0.0 { m.widthIncludingTrailingWhitespace.min(max_w) } else { m.widthIncludingTrailingWhitespace };
            Some(Text { layout, width, baseline, line_h, lines: shown })
        }
    }

    pub fn text_width(&self, text: &str, f: &Font) -> f32 {
        self.layout(text, f, 0.0, 1).map(|t| t.width).unwrap_or(0.0)
    }
}

#[derive(PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    family: Family,
    weight: u16,
    size: u32,
    tracking: u32,
    upper: bool,
    max_w: u32,
    lines: u32,
}

#[derive(Clone)]
pub struct Text {
    layout: IDWriteTextLayout,
    pub width: f32,
    /// Abstand Oberkante → Grundlinie der ersten Zeile
    pub baseline: f32,
    pub line_h: f32,
    pub lines: u32,
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ── Fläche: ein klickdurchlässiges Fenster mit eigener Bitmap ────────────────────────────────────────────────────

pub struct Surface {
    /// None: nur eine Bitmap im Speicher (Tacho: das Bild geht als Textur ans Plugin)
    hwnd: Option<HWND>,
    dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    dashed: ID2D1StrokeStyle,
    images: HashMap<u64, ID2D1Bitmap>,
    shown: bool,
    bits: *mut u8,
}

impl Surface {
    pub fn new(g: &Gfx) -> windows::core::Result<Surface> {
        Self::create(g, true)
    }

    /// Ohne Fenster: zeichnen und mit `pixels` auslesen
    pub fn offscreen(g: &Gfx) -> windows::core::Result<Surface> {
        Self::create(g, false)
    }

    fn create(g: &Gfx, window: bool) -> windows::core::Result<Surface> {
        unsafe {
            let hwnd = if !window { None } else { Some(CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                g.class,
                w!("OPC Overlay"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?) };
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = g.d2d.CreateDCRenderTarget(&props)?;
            let brush = rt.CreateSolidColorBrush(&Color::rgb(255, 255, 255).d2d(), None)?;
            let round = g.d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            let dashed = g.d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_FLAT,
                    endCap: D2D1_CAP_STYLE_FLAT,
                    dashCap: D2D1_CAP_STYLE_FLAT,
                    dashStyle: D2D1_DASH_STYLE_CUSTOM,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                Some(&[4.0, 3.0]),
            )?;
            let dc = CreateCompatibleDC(None);
            Ok(Surface { hwnd, dc, dib: HBITMAP::default(), old: HGDIOBJ::default(), w: 0, h: 0, rt, brush, round, dashed, images: HashMap::new(), shown: false, bits: std::ptr::null_mut() })
        }
    }

    fn ensure_size(&mut self, w: i32, h: i32) -> bool {
        if w == self.w && h == self.h && !self.dib.is_invalid() {
            return true;
        }
        unsafe {
            if !self.dib.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(dib) = CreateDIBSection(Some(self.dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                return false;
            };
            self.dib = dib;
            self.bits = bits as *mut u8;
            self.old = SelectObject(self.dc, dib.into());
            self.w = w;
            self.h = h;
        }
        true
    }

    /// Neu zeichnen (Größe in Bildschirmpixeln) und an (x, y) auf den Bildschirm bringen
    pub fn draw(&mut self, g: &Gfx, x: i32, y: i32, w: i32, h: i32, scale: f32, paint: impl FnOnce(&mut Canvas)) {
        let (w, h) = (w.max(1), h.max(1));
        if !self.ensure_size(w, h) {
            return;
        }
        unsafe {
            let rect = RECT { left: 0, top: 0, right: w, bottom: h };
            if self.rt.BindDC(self.dc, &rect).is_err() {
                return;
            }
            self.rt.BeginDraw();
            self.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.rt.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 });
            {
                let mut c = Canvas { g, rt: &self.rt, brush: &self.brush, round: &self.round, dashed: &self.dashed, images: &mut self.images, scale, fade: std::cell::Cell::new(1.0) };
                paint(&mut c);
            }
            if self.rt.EndDraw(None, None).is_err() {
                // Render-Target verloren (selten bei Software): Bilder neu anlegen
                self.images.clear();
                return;
            }
            let Some(hwnd) = self.hwnd else { return };
            let screen = GetDC(None);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                Some(&POINT { x, y }),
                Some(&SIZE { cx: w, cy: h }),
                Some(self.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
        }
    }

    /// Zuletzt gezeichnete Pixel (BGRA, vormultipliziert, oberste Zeile zuerst)
    #[allow(dead_code)]
    pub fn pixels(&self) -> (i32, i32, Vec<u8>) {
        (self.w, self.h, self.pixel_slice().to_vec())
    }

    /// Wie `pixels`, ohne Kopie (gültig bis zum nächsten `draw`)
    pub fn pixel_slice(&self) -> &[u8] {
        let n = (self.w * self.h * 4) as usize;
        if self.bits.is_null() {
            &[]
        } else {
            // SAFETY: die DIB gehört dieser Fläche und ist w × h × 4 Bytes groß, solange sie nicht neu angelegt wird
            unsafe { std::slice::from_raw_parts(self.bits, n) }
        }
    }

    pub fn show(&mut self, show: bool) {
        if self.shown == show {
            return;
        }
        self.shown = show;
        if let Some(hwnd) = self.hwnd {
            unsafe {
                let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.dib.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.dib.into());
            }
            let _ = DeleteDC(self.dc);
            if let Some(hwnd) = self.hwnd {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

// ── Zeichnen ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// Bild in BGRA (vormultipliziert), für `Canvas::image`
pub struct Image {
    pub key: u64,
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.w, self.h)
    }
}

impl Image {
    /// Aus RGBA (nicht vormultipliziert)
    pub fn from_rgba(key: u64, w: u32, h: u32, rgba: &[u8]) -> Image {
        let mut bgra = Vec::with_capacity(rgba.len());
        for px in rgba.chunks_exact(4) {
            let a = px[3] as u32;
            bgra.extend_from_slice(&[(px[2] as u32 * a / 255) as u8, (px[1] as u32 * a / 255) as u8, (px[0] as u32 * a / 255) as u8, a as u8]);
        }
        Image { key, w, h, bgra }
    }
}

pub struct Canvas<'a> {
    pub g: &'a Gfx,
    rt: &'a ID2D1DCRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    round: &'a ID2D1StrokeStyle,
    dashed: &'a ID2D1StrokeStyle,
    images: &'a mut HashMap<u64, ID2D1Bitmap>,
    #[allow(dead_code)]
    pub scale: f32,
    /// Deckkraft für alles Folgende (Ein-/Ausblenden)
    fade: std::cell::Cell<f32>,
}

fn rf(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

impl Canvas<'_> {
    fn b(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.alpha(self.fade.get()).d2d()) };
        self.brush
    }

    pub fn set_fade(&self, f: f32) {
        self.fade.set(f.clamp(0.0, 1.0));
    }

    fn target(&self) -> &ID2D1RenderTarget {
        self.rt
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        if w <= 0.0 || h <= 0.0 || c.a <= 0.0 {
            return;
        }
        unsafe { self.target().FillRectangle(&rf(x, y, w, h), self.b(c)) };
    }

    pub fn rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        if w <= 0.0 || h <= 0.0 || c.a <= 0.0 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT { rect: rf(x, y, w, h), radiusX: r, radiusY: r };
        unsafe { self.target().FillRoundedRectangle(&rr, self.b(c)) };
    }

    /// Rahmen innen an der Kante (wie CSS border)
    pub fn stroke_rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Color, dashed: bool) {
        if c.a <= 0.0 || width <= 0.0 {
            return;
        }
        let half = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: rf(x + half, y + half, w - width, h - width), radiusX: (r - half).max(0.0), radiusY: (r - half).max(0.0) };
        unsafe {
            let style = if dashed { Some(self.dashed) } else { None };
            self.target().DrawRoundedRectangle(&rr, self.b(c), width, style);
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color, round_caps: bool) {
        unsafe {
            let style = if round_caps { Some(self.round) } else { None };
            self.target().DrawLine(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 }, self.b(c), width, style);
        }
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        if c.a <= 0.0 {
            return;
        }
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe { self.target().FillEllipse(&e, self.b(c)) };
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, r: f32, width: f32, c: Color) {
        if c.a <= 0.0 {
            return;
        }
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe { self.target().DrawEllipse(&e, self.b(c), width, None) };
    }

    /// Kreisbogen im Uhrzeigersinn von `from` bis `to` (Grad, 0 = rechts, wie SVG), runde Enden
    pub fn arc(&self, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32, c: Color) {
        self.arc_ex(cx, cy, r, from, to, width, c, true);
    }

    /// Wie `arc`; `round`: runde Enden (sonst gerade, wie SVG ohne stroke-linecap)
    pub fn arc_ex(&self, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32, c: Color, round: bool) {
        if to - from <= 0.01 || c.a <= 0.0 {
            return;
        }
        let pt = |deg: f32| {
            let a = deg.to_radians();
            Vector2 { X: cx + r * a.cos(), Y: cy + r * a.sin() }
        };
        unsafe {
            let Ok(path) = self.g.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(pt(from), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(to),
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if to - from > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            let style = if round { Some(self.round) } else { None };
            self.target().DrawGeometry(&path, self.b(c), width, style);
        }
    }

    /// Alles in `inner` um (cx, cy) mit `s` skaliert (SVG: translate(cx cy) scale(s) translate(-cx -cy))
    pub fn scaled_at(&self, cx: f32, cy: f32, s: f32, inner: impl FnOnce(&Self)) {
        if (s - 1.0).abs() < 1e-4 {
            inner(self);
            return;
        }
        self.placed(cx - s * cx, cy - s * cy, s, inner);
    }

    /// Alles in `inner` skaliert mit `s` und dann nach (ox, oy) verschoben (Punkt p → p · s + o)
    pub fn placed(&self, ox: f32, oy: f32, s: f32, inner: impl FnOnce(&Self)) {
        unsafe {
            let mut m = Matrix3x2::default();
            self.target().GetTransform(&mut m);
            let l = Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox, M32: oy };
            let r = Matrix3x2 {
                M11: l.M11 * m.M11 + l.M12 * m.M21,
                M12: l.M11 * m.M12 + l.M12 * m.M22,
                M21: l.M21 * m.M11 + l.M22 * m.M21,
                M22: l.M21 * m.M12 + l.M22 * m.M22,
                M31: l.M31 * m.M11 + l.M32 * m.M21 + m.M31,
                M32: l.M31 * m.M12 + l.M32 * m.M22 + m.M32,
            };
            self.target().SetTransform(&r);
            inner(self);
            self.target().SetTransform(&m);
        }
    }

    /// Weicher Schein um ein abgerundetes Rechteck (CSS box-shadow ohne Blur-Filter: einige Ringe nach außen)
    pub fn glow(&self, x: f32, y: f32, w: f32, h: f32, r: f32, spread: f32, c: Color) {
        let steps = 6;
        for i in (1..=steps).rev() {
            let d = spread * i as f32 / steps as f32;
            let a = c.a * (1.0 - i as f32 / (steps as f32 + 1.0)) / steps as f32 * 2.0;
            self.rrect(x - d, y - d, w + 2.0 * d, h + 2.0 * d, r + d, c.alpha(a / c.a.max(0.001)));
        }
    }

    /// Text mit der Grundlinie bei `baseline` (x = linke Kante)
    pub fn text(&self, t: &Text, x: f32, baseline: f32, c: Color) {
        unsafe {
            self.target().DrawTextLayout(
                Vector2 { X: x, Y: baseline - t.baseline },
                &t.layout,
                self.b(c),
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    /// Text mit leichtem Schatten (Design „Kontur“: lesbar direkt über dem Spiel)
    pub fn text_shadow(&self, t: &Text, x: f32, baseline: f32, c: Color) {
        let s = Color::rgba(0, 0, 0, 0.45);
        for (dx, dy) in [(0.0, 1.5), (1.0, 1.0), (-1.0, 1.0), (0.0, 2.5)] {
            self.text(t, x + dx, baseline + dy, s);
        }
        self.text(t, x, baseline, c);
    }

    /// Kurzform: setzen und zeichnen; gibt die Breite zurück
    pub fn label(&self, s: &str, f: &Font, x: f32, baseline: f32, max_w: f32, c: Color) -> f32 {
        match self.g.layout(s, f, max_w, 1) {
            Some(t) => {
                self.text(&t, x, baseline, c);
                t.width
            }
            None => 0.0,
        }
    }

    /// Alles in `inner` auf das abgerundete Rechteck beschnitten (ohne Radius wie `clipped`)
    pub fn clipped_round(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, inner: impl FnOnce(&mut Self)) {
        if radius <= 0.0 {
            return self.clipped(x, y, w, h, inner);
        }
        let dst = rf(x, y, w, h);
        let pushed = unsafe {
            match (
                self.g.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: dst, radiusX: radius, radiusY: radius }),
                self.rt.CreateLayer(None),
            ) {
                (Ok(geo), Ok(layer)) => {
                    let params = D2D1_LAYER_PARAMETERS {
                        contentBounds: dst,
                        geometricMask: std::mem::ManuallyDrop::new(Some(geo.cast().unwrap())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 },
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    };
                    self.target().PushLayer(&params, &layer);
                    // Der Parameter-Block hält eine Referenz: freigeben, nachdem PushLayer sie übernommen hat
                    let mut params = params;
                    std::mem::ManuallyDrop::drop(&mut params.geometricMask);
                    true
                }
                _ => false,
            }
        };
        if !pushed {
            return self.clipped(x, y, w, h, inner);
        }
        inner(self);
        unsafe { self.target().PopLayer() };
    }

    /// Alles in `inner` auf das Rechteck beschnitten
    pub fn clipped(&mut self, x: f32, y: f32, w: f32, h: f32, inner: impl FnOnce(&mut Self)) {
        unsafe { self.target().PushAxisAlignedClip(&rf(x, y, w, h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        inner(self);
        unsafe { self.target().PopAxisAlignedClip() };
    }

    /// Ein jedes Bild neues Pixelbild (BGRA, deckend) 1:1 an (x, y) – Karte/3D-Ansicht des Tachos. Die Bitmap bleibt
    /// unter `key` liegen und wird nur neu beschrieben.
    pub fn frame(&mut self, key: u64, bgra: &[u8], w: u32, h: u32, x: f32, y: f32) {
        self.frame_sized(key, bgra, w, h, x, y, w as f32, h as f32);
    }

    /// Wie `frame`, aber auf `dw` × `dh` gestreckt (Overlay-Karte: in Bildschirmpixeln gerechnet, in CSS-Pixeln
    /// platziert). `bgra` ist vormultipliziert.
    pub fn frame_sized(&mut self, key: u64, bgra: &[u8], w: u32, h: u32, x: f32, y: f32, dw: f32, dh: f32) {
        if bgra.len() < (w * h * 4) as usize || w == 0 || h == 0 {
            return;
        }
        unsafe {
            let reuse = self.images.get(&key).filter(|b| {
                let s = b.GetPixelSize();
                s.width == w && s.height == h
            });
            let bmp = match reuse {
                Some(b) => {
                    if b.CopyFromMemory(None, bgra.as_ptr() as _, w * 4).is_err() {
                        return;
                    }
                    b.clone()
                }
                None => {
                    let props = D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    };
                    let Ok(b) = self.rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(bgra.as_ptr() as _), w * 4, &props) else { return };
                    self.images.insert(key, b.clone());
                    b
                }
            };
            let dst = rf(x, y, dw, dh);
            self.target().DrawBitmap(&bmp, Some(&dst), self.fade.get(), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }

    /// Bild in ein Rechteck („cover“: füllt es, schneidet über), optional mit runden Ecken und Deckkraft
    pub fn image(&mut self, img: &Image, x: f32, y: f32, w: f32, h: f32, radius: f32, opacity: f32) {
        unsafe {
            let bmp = match self.images.get(&img.key) {
                Some(b) => b.clone(),
                None => {
                    let props = D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    };
                    let Ok(b) = self.rt.CreateBitmap(
                        D2D_SIZE_U { width: img.w, height: img.h },
                        Some(img.bgra.as_ptr() as _),
                        img.w * 4,
                        &props,
                    ) else {
                        return;
                    };
                    if self.images.len() > 160 {
                        self.images.clear();
                    }
                    self.images.insert(img.key, b.clone());
                    b
                }
            };
            // cover: Quellausschnitt mit dem Seitenverhältnis des Ziels
            let (iw, ih) = (img.w as f32, img.h as f32);
            let (sw, sh) = if iw / ih > w / h { (ih * w / h, ih) } else { (iw, iw * h / w) };
            let src = rf((iw - sw) / 2.0, (ih - sh) / 2.0, sw, sh);
            let dst = rf(x, y, w, h);
            let clip = radius > 0.0;
            let mut layer_pushed = false;
            if clip {
                if let (Ok(geo), Ok(layer)) = (
                    self.g.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: dst, radiusX: radius, radiusY: radius }),
                    self.rt.CreateLayer(None),
                ) {
                    let params = D2D1_LAYER_PARAMETERS {
                        contentBounds: dst,
                        geometricMask: std::mem::ManuallyDrop::new(Some(geo.cast().unwrap())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 },
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    };
                    self.target().PushLayer(&params, &layer);
                    // Der Parameter-Block hält eine Referenz: freigeben, nachdem PushLayer sie übernommen hat
                    let mut params = params;
                    std::mem::ManuallyDrop::drop(&mut params.geometricMask);
                    layer_pushed = true;
                }
            }
            self.target().DrawBitmap(&bmp, Some(&dst), opacity * self.fade.get(), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src));
            if layer_pushed {
                self.target().PopLayer();
            }
        }
    }
}

// ── SVG-Pfade (Symbole des Tachos: Abbiegepfeile, Spuren, Kontrollleuchten) ─────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub enum PathMode {
    /// Linie (runde Enden und Ecken, wie die SVG-Symbole mit stroke-linecap/-linejoin="round")
    Stroke(f32),
    Fill,
}

impl Canvas<'_> {
    /// SVG-Pfad (`d`, Befehle M L H V C A Z, auch klein) aus einer viewBox `0 0 vb vb`, an (x, y) mit Kantenlänge `size`
    pub fn svg_path(&self, d: &str, vb: f32, x: f32, y: f32, size: f32, mode: PathMode, c: Color) {
        use windows::Win32::Graphics::Direct2D::Common::{D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
        use windows::Win32::Graphics::Direct2D::D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE;
        let k = size / vb;
        let tf = |px: f32, py: f32| Vector2 { X: x + px * k, Y: y + py * k };
        let toks = tokenize(d);
        unsafe {
            let Ok(path) = self.g.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = path.Open() else { return };
            let fill = matches!(mode, PathMode::Fill);
            let begin = if fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
            let mut open = false;
            let (mut cx, mut cy, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
            let mut i = 0;
            let mut cmd = 'M';
            let num = |i: &mut usize| -> f32 {
                let v = match toks.get(*i) {
                    Some(Tok::Num(n)) => *n,
                    _ => 0.0,
                };
                *i += 1;
                v
            };
            while i < toks.len() {
                if let Tok::Cmd(ch) = toks[i] {
                    cmd = ch;
                    i += 1;
                    if ch == 'Z' || ch == 'z' {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                        cx = sx;
                        cy = sy;
                        continue;
                    }
                }
                let rel = cmd.is_ascii_lowercase();
                let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
                match cmd.to_ascii_uppercase() {
                    'M' => {
                        let (nx, ny) = (num(&mut i) + ox, num(&mut i) + oy);
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(tf(nx, ny), begin);
                        open = true;
                        (cx, cy, sx, sy) = (nx, ny, nx, ny);
                        // Weitere Zahlenpaare nach M gelten als L
                        cmd = if rel { 'l' } else { 'L' };
                    }
                    'L' => {
                        let (nx, ny) = (num(&mut i) + ox, num(&mut i) + oy);
                        sink.AddLine(tf(nx, ny));
                        (cx, cy) = (nx, ny);
                    }
                    'H' => {
                        let nx = num(&mut i) + ox;
                        sink.AddLine(tf(nx, cy));
                        cx = nx;
                    }
                    'V' => {
                        let ny = num(&mut i) + oy;
                        sink.AddLine(tf(cx, ny));
                        cy = ny;
                    }
                    'C' => {
                        let (x1, y1) = (num(&mut i) + ox, num(&mut i) + oy);
                        let (x2, y2) = (num(&mut i) + ox, num(&mut i) + oy);
                        let (nx, ny) = (num(&mut i) + ox, num(&mut i) + oy);
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: tf(x1, y1), point2: tf(x2, y2), point3: tf(nx, ny) });
                        (cx, cy) = (nx, ny);
                    }
                    'A' => {
                        let (rx, ry) = (num(&mut i), num(&mut i));
                        let rot = num(&mut i);
                        let large = num(&mut i) != 0.0;
                        let sweep = num(&mut i) != 0.0;
                        let (nx, ny) = (num(&mut i) + ox, num(&mut i) + oy);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: tf(nx, ny),
                            size: D2D_SIZE_F { width: rx * k, height: ry * k },
                            rotationAngle: rot,
                            sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                            arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                        });
                        (cx, cy) = (nx, ny);
                    }
                    _ => i += 1,
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            if sink.Close().is_err() {
                return;
            }
            match mode {
                PathMode::Stroke(w) => self.target().DrawGeometry(&path, self.b(c), w * k, Some(self.round)),
                PathMode::Fill => self.target().FillGeometry(&path, self.b(c), None),
            }
        }
    }

    /// Gefülltes Vieleck
    pub fn polygon(&self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        let mut d = String::new();
        for (i, (x, y)) in pts.iter().enumerate() {
            d.push_str(&format!("{}{x} {y} ", if i == 0 { 'M' } else { 'L' }));
        }
        d.push('Z');
        self.svg_path(&d, 1.0, 0.0, 0.0, 1.0, PathMode::Fill, c);
    }

    /// Text mit Ausrichtung wie SVG text-anchor (`anchor` 0 links, 0.5 Mitte, 1 rechts); Grundlinie bei `baseline`
    pub fn text_at(&self, s: &str, f: &Font, x: f32, baseline: f32, anchor: f32, c: Color) -> f32 {
        match self.g.layout(s, f, 0.0, 1) {
            Some(t) => {
                self.text(&t, x - t.width * anchor, baseline, c);
                t.width
            }
            None => 0.0,
        }
    }
}

enum Tok {
    Cmd(char),
    Num(f32),
}

fn tokenize(d: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            out.push(Tok::Cmd(c));
            i += 1;
        } else if c.is_ascii_digit() || c == '-' || c == '.' || c == '+' {
            let start = i;
            i += 1;
            let mut dot = c == '.';
            while i < b.len() {
                let ch = b[i] as char;
                if ch.is_ascii_digit() {
                    i += 1;
                } else if ch == '.' && !dot {
                    dot = true;
                    i += 1;
                } else if (ch == 'e' || ch == 'E') && i + 1 < b.len() {
                    i += 2;
                } else {
                    break;
                }
            }
            if let Ok(v) = d[start..i].parse::<f32>() {
                out.push(Tok::Num(v));
            }
        } else {
            i += 1;
        }
    }
    out
}
