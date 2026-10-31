//! Mesh export: binary STL and a minimal 3MF (spec §11). Units are mm.

use crate::mesh::Mesh;
use std::fmt::Write as _;
use std::io::{self, Write};

/// Binary STL: 80-byte header, u32 count, 50 bytes per triangle.
pub fn write_stl<W: Write>(mesh: &Mesh, name: &str, mut w: W) -> io::Result<()> {
    let mut header = [0u8; 80];
    let h = format!("makeshift {name}");
    let n = h.len().min(80);
    header[..n].copy_from_slice(&h.as_bytes()[..n]);
    w.write_all(&header)?;
    w.write_all(&(mesh.triangles.len() as u32).to_le_bytes())?;
    let mut buf = Vec::with_capacity(mesh.triangles.len() * 50);
    for (i, t) in mesh.triangles.iter().enumerate() {
        let n = mesh.triangle_normal(i);
        for c in n {
            buf.extend_from_slice(&(c as f32).to_le_bytes());
        }
        for &v in t {
            for c in mesh.positions[v as usize] {
                buf.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
    }
    w.write_all(&buf)
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
</Types>
"#;

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>
"#;

/// The `3D/3dmodel.model` document for one object.
pub fn model_xml(mesh: &Mesh, name: &str) -> String {
    model_xml_objects(&[(name, mesh)])
}

/// The `3D/3dmodel.model` document for several objects on one build plate
/// (one `<object>` and one build `<item>` each, ids from 1).
pub fn model_xml_objects(objects: &[(&str, &Mesh)]) -> String {
    let size: usize = objects
        .iter()
        .map(|(_, m)| 64 * (m.positions.len() + m.triangles.len()))
        .sum();
    let mut s = String::with_capacity(size + 512);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n");
    let _ = writeln!(s, "  <metadata name=\"Application\">makeshift</metadata>");
    s.push_str("  <resources>\n");
    for (i, (name, mesh)) in objects.iter().enumerate() {
        let _ = writeln!(
            s,
            "    <object id=\"{}\" type=\"model\" name=\"{}\">",
            i + 1,
            xml_escape(name)
        );
        s.push_str("      <mesh>\n        <vertices>\n");
        for p in &mesh.positions {
            let _ = writeln!(
                s,
                "          <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>",
                fmt_num(p[0]),
                fmt_num(p[1]),
                fmt_num(p[2])
            );
        }
        s.push_str("        </vertices>\n        <triangles>\n");
        for t in &mesh.triangles {
            let _ = writeln!(
                s,
                "          <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                t[0], t[1], t[2]
            );
        }
        s.push_str("        </triangles>\n      </mesh>\n    </object>\n");
    }
    s.push_str("  </resources>\n  <build>\n");
    for i in 0..objects.len() {
        let _ = writeln!(s, "    <item objectid=\"{}\"/>", i + 1);
    }
    s.push_str("  </build>\n</model>\n");
    s
}

/// A debug 3MF of one mesh with a colour per vertex (the 3MF materials
/// extension: an `m:colorgroup` with one colour per vertex, and each
/// triangle's `p1`/`p2`/`p3` naming its corners' colours, which viewers
/// blend). For `compare --heatmap`; never used for printable output.
/// `colors` has one `[r, g, b]` per position.
pub fn write_3mf_vertex_colors<W: Write>(
    mesh: &Mesh,
    name: &str,
    colors: &[[u8; 3]],
    w: W,
) -> io::Result<()> {
    if colors.len() != mesh.positions.len() {
        return Err(io::Error::other(format!(
            "{} colours for {} vertices",
            colors.len(),
            mesh.positions.len()
        )));
    }
    let mut s = String::with_capacity(96 * (mesh.positions.len() + mesh.triangles.len()) + 512);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" xmlns:m=\"http://schemas.microsoft.com/3dmanufacturing/material/2015/02\">\n");
    let _ = writeln!(s, "  <metadata name=\"Application\">makeshift</metadata>");
    s.push_str("  <resources>\n    <m:colorgroup id=\"1\">\n");
    for c in colors {
        let _ = writeln!(
            s,
            "      <m:color color=\"#{:02X}{:02X}{:02X}\"/>",
            c[0], c[1], c[2]
        );
    }
    s.push_str("    </m:colorgroup>\n");
    let _ = writeln!(
        s,
        "    <object id=\"2\" type=\"model\" name=\"{}\" pid=\"1\" pindex=\"0\">",
        xml_escape(name)
    );
    s.push_str("      <mesh>\n        <vertices>\n");
    for p in &mesh.positions {
        let _ = writeln!(
            s,
            "          <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>",
            fmt_num(p[0]),
            fmt_num(p[1]),
            fmt_num(p[2])
        );
    }
    s.push_str("        </vertices>\n        <triangles>\n");
    for t in &mesh.triangles {
        let _ = writeln!(
            s,
            "          <triangle v1=\"{0}\" v2=\"{1}\" v3=\"{2}\" pid=\"1\" p1=\"{0}\" p2=\"{1}\" p3=\"{2}\"/>",
            t[0], t[1], t[2]
        );
    }
    s.push_str("        </triangles>\n      </mesh>\n    </object>\n  </resources>\n  <build>\n    <item objectid=\"2\"/>\n  </build>\n</model>\n");
    let entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("3D/3dmodel.model", s.as_bytes()),
    ];
    write_zip(w, &entries)
}

/// 3MF package (a zip with stored entries; 3MF allows uncompressed parts).
pub fn write_3mf<W: Write>(mesh: &Mesh, name: &str, w: W) -> io::Result<()> {
    write_3mf_objects(&[(name, mesh)], w)
}

/// 3MF package with several objects (e.g. a two-colour part, spec §11).
pub fn write_3mf_objects<W: Write>(objects: &[(&str, &Mesh)], w: W) -> io::Result<()> {
    write_3mf_package(objects, &[], w)
}

/// 3MF package with extra entries after the model, such as slicer configs
/// (`Metadata/…config`, XML). Without extras the bytes are those of
/// [`write_3mf_objects`].
pub fn write_3mf_package<W: Write>(
    objects: &[(&str, &Mesh)],
    extra: &[(&str, &[u8])],
    w: W,
) -> io::Result<()> {
    let model = model_xml_objects(objects);
    let types = if extra.iter().any(|(n, _)| n.ends_with(".config")) {
        CONTENT_TYPES.replace(
            "</Types>",
            "  <Default Extension=\"config\" ContentType=\"text/xml\"/>\n</Types>",
        )
    } else {
        CONTENT_TYPES.to_string()
    };
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("3D/3dmodel.model", model.as_bytes()),
    ];
    entries.extend_from_slice(extra);
    write_zip(w, &entries)
}

fn fmt_num(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// --- minimal zip (store only) ---------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *e = c;
        }
        t
    });
    !data.iter().fold(!0u32, |c, &b| {
        t[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8)
    })
}

pub(crate) fn write_zip<W: Write>(mut w: W, entries: &[(&str, &[u8])]) -> io::Result<()> {
    let mut central = Vec::new();
    let mut offset: u32 = 0;
    // DOS date/time: 1980-01-01 00:00 (deterministic output)
    let (time, date) = (0u16, (1u16 << 5) | 1);
    for (name, data) in entries {
        let crc = crc32(data);
        let len = u32::try_from(data.len()).map_err(|_| io::Error::other("zip entry > 4 GiB"))?;
        let mut local = Vec::new();
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes()); // version needed
        local.extend_from_slice(&0u16.to_le_bytes()); // flags
        local.extend_from_slice(&0u16.to_le_bytes()); // method: store
        local.extend_from_slice(&time.to_le_bytes());
        local.extend_from_slice(&date.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&len.to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        w.write_all(&local)?;
        w.write_all(data)?;

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&time.to_le_bytes());
        central.extend_from_slice(&date.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        // extra len, comment len, disk start, internal attrs (2 each), external attrs (4)
        central.extend_from_slice(&[0u8; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
        offset = offset
            .checked_add(local.len() as u32 + len)
            .ok_or_else(|| io::Error::other("zip > 4 GiB"))?;
    }
    w.write_all(&central)?;
    let mut end = Vec::new();
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&[0u8; 4]); // disk numbers
    end.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    end.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    end.extend_from_slice(&(central.len() as u32).to_le_bytes());
    end.extend_from_slice(&offset.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    w.write_all(&end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_known_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn fmt_num_trims() {
        assert_eq!(fmt_num(1.5), "1.5");
        assert_eq!(fmt_num(2.0), "2");
        assert_eq!(fmt_num(-0.0000001), "0");
    }

    #[test]
    fn vertex_colours() {
        let mesh = Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
            face_of_tri: vec![0],
        };
        let mut a = Vec::new();
        write_3mf_vertex_colors(
            &mesh,
            "m",
            &[[255, 0, 0], [255, 255, 255], [0, 0, 255]],
            &mut a,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&a);
        assert!(text.contains("<m:color color=\"#FF0000\"/>"));
        assert!(text.contains("p1=\"0\" p2=\"1\" p3=\"2\""));
        let mut b = Vec::new();
        write_3mf_vertex_colors(
            &mesh,
            "m",
            &[[255, 0, 0], [255, 255, 255], [0, 0, 255]],
            &mut b,
        )
        .unwrap();
        assert_eq!(a, b);
        assert!(write_3mf_vertex_colors(&mesh, "m", &[[0, 0, 0]], &mut Vec::new()).is_err());
    }
}
