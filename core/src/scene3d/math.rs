//! Kleine 3D-Mathematik: Matrizen spaltenweise (m[Spalte][Zeile]) wie HLSL sie standardmäßig liest, rechtshändig
//! wie Three.js (y oben, die Kamera blickt nach −z), Tiefe 0..1 wie Direct3D.

pub type Mat4 = [[f32; 4]; 4];
pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-9);
    [a[0] / l, a[1] / l, a[2] / l]
}

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut r = [[0.0; 4]; 4];
    for (c, col) in r.iter_mut().enumerate() {
        for (row, v) in col.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[k][row] * b[c][k]).sum();
        }
    }
    r
}

pub fn transform(m: &Mat4, p: V3) -> [f32; 4] {
    let mut r = [0.0; 4];
    for (row, v) in r.iter_mut().enumerate() {
        *v = m[0][row] * p[0] + m[1][row] * p[1] + m[2][row] * p[2] + m[3][row];
    }
    r
}

pub fn look_at(eye: V3, target: V3, up: V3) -> Mat4 {
    let f = norm(sub(target, eye));
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ]
}

/// Perspektive: senkrechter Öffnungswinkel in Grad, Tiefe 0..1
pub fn perspective(fov_y_deg: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y_deg.to_radians() / 2.0).tan();
    let r = far / (near - far);
    [[f / aspect, 0.0, 0.0, 0.0], [0.0, f, 0.0, 0.0], [0.0, 0.0, r, -1.0], [0.0, 0.0, r * near, 0.0]]
}

/// Drehung um y (Bogenmaß) und Verschiebung: so stehen die Fahrzeuge (Modell +x = vorn)
pub fn yaw_translate(yaw: f32, t: V3) -> Mat4 {
    let (s, c) = yaw.sin_cos();
    [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [t[0], t[1], t[2], 1.0]]
}

/// Spiegeln an x im Bild (Außenspiegel)
pub fn flip_x(m: &Mat4) -> Mat4 {
    let mut r = *m;
    for col in r.iter_mut() {
        col[0] = -col[0];
    }
    r
}
