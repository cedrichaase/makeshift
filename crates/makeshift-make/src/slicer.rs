//! Slicer settings in the 3MF (spec §16.7): the derived layer height,
//! perimeters and infill as **per-object** settings, which PrusaSlicer
//! (`Metadata/Slic3r_PE_model.config`) and OrcaSlicer / Bambu Studio
//! (`Metadata/model_settings.config`) apply on top of whatever printer and
//! filament presets the user has selected.
//!
//! No project config (`Slic3r_PE.config`, `project_settings.config`) is
//! written: a slicer fills every key a project config leaves out with its
//! built-in default, which would replace the user's printer preset. Each
//! slicer ignores the other's file. Checked against PrusaSlicer 2.9.2 and
//! OrcaSlicer's `bbs_3mf.cpp` (2026-10-14).

/// One per-object setting, by its name in each slicer.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub prusa: &'static str,
    pub orca: &'static str,
    pub value: String,
}

/// The extra 3MF entries for `objects` (name, triangle count), ids from 1
/// as `makeshift_kernel::export` numbers them. Empty without settings.
pub fn model_configs(
    objects: &[(&str, usize)],
    settings: &[Setting],
) -> Vec<(&'static str, Vec<u8>)> {
    if settings.is_empty() || objects.is_empty() {
        return Vec::new();
    }
    let mut prusa = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    let mut orca = prusa.clone();
    for (i, (name, tris)) in objects.iter().enumerate() {
        let name = xml_escape(name);
        prusa.push_str(&format!(
            " <object id=\"{}\" instances_count=\"1\">\n  <metadata type=\"object\" key=\"name\" value=\"{name}\"/>\n",
            i + 1
        ));
        orca.push_str(&format!(
            " <object id=\"{}\">\n  <metadata key=\"name\" value=\"{name}\"/>\n",
            i + 1
        ));
        for s in settings {
            let v = xml_escape(&s.value);
            prusa.push_str(&format!(
                "  <metadata type=\"object\" key=\"{}\" value=\"{v}\"/>\n",
                s.prusa
            ));
            orca.push_str(&format!("  <metadata key=\"{}\" value=\"{v}\"/>\n", s.orca));
        }
        // PrusaSlicer takes an object's volumes from this file once it has
        // metadata: without one, the object would have no geometry
        prusa.push_str(&format!(
            "  <volume firstid=\"0\" lastid=\"{}\">\n   <metadata type=\"volume\" key=\"name\" value=\"{name}\"/>\n  </volume>\n </object>\n",
            tris.saturating_sub(1)
        ));
        orca.push_str(" </object>\n");
    }
    prusa.push_str("</config>\n");
    orca.push_str("</config>\n");
    vec![
        ("Metadata/Slic3r_PE_model.config", prusa.into_bytes()),
        ("Metadata/model_settings.config", orca.into_bytes()),
    ]
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_slicers_get_their_keys() {
        let s = [Setting {
            prusa: "perimeters",
            orca: "wall_loops",
            value: "3".into(),
        }];
        let out = model_configs(&[("a&b", 12)], &s);
        let prusa = String::from_utf8(out[0].1.clone()).unwrap();
        let orca = String::from_utf8(out[1].1.clone()).unwrap();
        assert!(prusa.contains("key=\"perimeters\" value=\"3\""), "{prusa}");
        assert!(
            prusa.contains("<volume firstid=\"0\" lastid=\"11\">"),
            "{prusa}"
        );
        assert!(prusa.contains("value=\"a&amp;b\""), "{prusa}");
        assert!(
            orca.contains("<metadata key=\"wall_loops\" value=\"3\"/>"),
            "{orca}"
        );
        assert!(model_configs(&[("a", 1)], &[]).is_empty());
    }
}
