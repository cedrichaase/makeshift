//! Slicer settings in the 3MF (spec §16.7): the derived layer height,
//! perimeters and infill as **per-object** settings, which PrusaSlicer
//! (`Metadata/Slic3r_PE_model.config`) and OrcaSlicer / Bambu Studio
//! (`Metadata/model_settings.config`) apply on top of whatever printer and
//! filament presets the user has selected.
//!
//! When the machine profile names its slicer presets, the 3MF also selects
//! them in OrcaSlicer (`Metadata/project_settings.config`): the printer,
//! the print (process) and one filament per material, each object on its
//! filament. Orca fills every key such a project config leaves out from
//! the **named system preset** (its `different_settings_to_system` is
//! empty), so the presets open unmodified; a name the slicer doesn't have
//! comes up as a new preset of defaults. Checked against OrcaSlicer 2.4.2
//! (`PresetCollection::load_external_preset`) and its bundled Creality
//! presets (2026-10-16).
//!
//! PrusaSlicer gets no project config (`Slic3r_PE.config`): it applies a
//! loaded config over its built-in defaults, not over the named preset, so
//! a partial one would replace the user's printer preset. Each slicer
//! ignores the other's files. Checked against PrusaSlicer 2.9.2 and 2.9.6.

/// One per-object setting, by its name in each slicer.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub prusa: &'static str,
    pub orca: &'static str,
    pub value: String,
}

/// One object of the 3MF, ids from 1 as `makeshift_kernel::export`
/// numbers them.
#[derive(Clone, Debug, PartialEq)]
pub struct Object<'a> {
    pub name: &'a str,
    pub triangles: usize,
    pub settings: &'a [Setting],
    /// The object's filament, an index into [`Project::filaments`].
    pub filament: Option<usize>,
}

/// The OrcaSlicer presets a 3MF selects, by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub printer: String,
    pub print: String,
    /// Filament presets, one per slot; at least one.
    pub filaments: Vec<String>,
    /// Orca's `curr_bed_type` (`High Temp Plate`); `None` writes Orca's
    /// own default for printers without one, [`DEFAULT_BED`].
    pub bed: Option<String>,
}

/// What OrcaSlicer picks for a printer whose preset has no
/// `default_bed_type` (`Preset::get_default_bed_type`): `btPEI`, shown as
/// "Smooth High Temp Plate". The config default (Cool Plate) would be
/// wrong for most printers.
pub const DEFAULT_BED: &str = "High Temp Plate";

/// Slot colours, only to tell filaments apart in the slicer: Orca's own
/// default first.
const COLOURS: [&str; 6] = [
    "#F2754E", "#2E8BC0", "#5BA85B", "#E6C229", "#8E5BB0", "#D9D9D9",
];

/// The extra 3MF entries: per-object settings for both slicers when any
/// object has settings, and Orca's project config with `project`. Empty
/// with neither.
pub fn model_configs(
    objects: &[Object],
    project: Option<&Project>,
) -> Vec<(&'static str, Vec<u8>)> {
    let project = project.filter(|p| !p.filaments.is_empty());
    let any_settings = objects.iter().any(|o| !o.settings.is_empty());
    if objects.is_empty() || (!any_settings && project.is_none()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if any_settings {
        out.push(("Metadata/Slic3r_PE_model.config", prusa(objects)));
    }
    out.push(("Metadata/model_settings.config", orca(objects, project)));
    if let Some(p) = project {
        out.push(("Metadata/project_settings.config", project_json(p)));
    }
    out
}

fn prusa(objects: &[Object]) -> Vec<u8> {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for (i, o) in objects.iter().enumerate() {
        let name = xml_escape(o.name);
        s.push_str(&format!(
            " <object id=\"{}\" instances_count=\"1\">\n  <metadata type=\"object\" key=\"name\" value=\"{name}\"/>\n",
            i + 1
        ));
        for st in o.settings {
            s.push_str(&format!(
                "  <metadata type=\"object\" key=\"{}\" value=\"{}\"/>\n",
                st.prusa,
                xml_escape(&st.value)
            ));
        }
        // PrusaSlicer takes an object's volumes from this file once it has
        // metadata: without one, the object would have no geometry
        s.push_str(&format!(
            "  <volume firstid=\"0\" lastid=\"{}\">\n   <metadata type=\"volume\" key=\"name\" value=\"{name}\"/>\n  </volume>\n </object>\n",
            o.triangles.saturating_sub(1)
        ));
    }
    s.push_str("</config>\n");
    s.into_bytes()
}

fn orca(objects: &[Object], project: Option<&Project>) -> Vec<u8> {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for (i, o) in objects.iter().enumerate() {
        s.push_str(&format!(
            " <object id=\"{}\">\n  <metadata key=\"name\" value=\"{}\"/>\n",
            i + 1,
            xml_escape(o.name)
        ));
        if project.is_some() {
            // extruders count from 1; an object without a filament of its
            // own prints with the first
            s.push_str(&format!(
                "  <metadata key=\"extruder\" value=\"{}\"/>\n",
                o.filament.unwrap_or(0) + 1
            ));
        }
        for st in o.settings {
            s.push_str(&format!(
                "  <metadata key=\"{}\" value=\"{}\"/>\n",
                st.orca,
                xml_escape(&st.value)
            ));
        }
        s.push_str(" </object>\n");
    }
    s.push_str("</config>\n");
    s.into_bytes()
}

/// Orca reads the filament count from `filament_colour`, which must be
/// as long as `filament_settings_id`. `different_settings_to_system` has
/// one slot per preset (print, each filament, printer), all empty: every
/// key comes from the named preset.
fn project_json(p: &Project) -> Vec<u8> {
    let list = |v: &[String]| {
        v.iter()
            .map(|x| json_string(x))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let colours: Vec<String> = (0..p.filaments.len())
        .map(|i| COLOURS[i % COLOURS.len()].to_string())
        .collect();
    let diff = vec![String::new(); p.filaments.len() + 2];
    let s = format!(
        "{{\n  \"name\": \"project_settings\",\n  \"from\": \"project\",\n  \"printer_technology\": \"FFF\",\n  \"printer_settings_id\": {},\n  \"print_settings_id\": {},\n  \"filament_settings_id\": [{}],\n  \"filament_colour\": [{}],\n  \"different_settings_to_system\": [{}],\n  \"curr_bed_type\": {}\n}}\n",
        json_string(&p.printer),
        json_string(&p.print),
        list(&p.filaments),
        list(&colours),
        list(&diff),
        json_string(p.bed.as_deref().unwrap_or(DEFAULT_BED)),
    );
    s.into_bytes()
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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

    fn text(out: &[(&str, Vec<u8>)], name: &str) -> String {
        let (_, b) = out.iter().find(|(n, _)| *n == name).expect(name);
        String::from_utf8(b.clone()).unwrap()
    }

    #[test]
    fn both_slicers_get_their_keys() {
        let s = [Setting {
            prusa: "perimeters",
            orca: "wall_loops",
            value: "3".into(),
        }];
        let o = Object {
            name: "a&b",
            triangles: 12,
            settings: &s,
            filament: None,
        };
        let out = model_configs(&[o.clone()], None);
        assert_eq!(out.len(), 2);
        let prusa = text(&out, "Metadata/Slic3r_PE_model.config");
        let orca = text(&out, "Metadata/model_settings.config");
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
        assert!(!orca.contains("extruder"), "{orca}");
        let bare = Object { settings: &[], ..o };
        assert!(model_configs(&[bare], None).is_empty());
    }

    #[test]
    fn project_selects_presets_and_filaments() {
        let p = Project {
            printer: "Creality K1 (0.4 nozzle)".into(),
            print: "0.20mm Standard @Creality K1 (0.4 nozzle)".into(),
            filaments: vec!["Creality Generic PETG".into(), "Say \"hi\"".into()],
            bed: None,
        };
        let objs = [
            Object {
                name: "a",
                triangles: 4,
                settings: &[],
                filament: Some(1),
            },
            Object {
                name: "b",
                triangles: 4,
                settings: &[],
                filament: None,
            },
        ];
        let out = model_configs(&objs, Some(&p));
        // no settings: nothing for PrusaSlicer
        assert_eq!(out.len(), 2);
        let orca = text(&out, "Metadata/model_settings.config");
        assert!(
            orca.contains(" <object id=\"1\">\n  <metadata key=\"name\" value=\"a\"/>\n  <metadata key=\"extruder\" value=\"2\"/>"),
            "{orca}"
        );
        assert!(orca.contains("key=\"extruder\" value=\"1\""), "{orca}");
        let json = text(&out, "Metadata/project_settings.config");
        assert!(
            json.contains("\"printer_settings_id\": \"Creality K1 (0.4 nozzle)\""),
            "{json}"
        );
        assert!(
            json.contains(
                "\"filament_settings_id\": [\"Creality Generic PETG\", \"Say \\\"hi\\\"\"]"
            ),
            "{json}"
        );
        assert!(
            json.contains("\"filament_colour\": [\"#F2754E\", \"#2E8BC0\"]"),
            "{json}"
        );
        assert!(
            json.contains("\"different_settings_to_system\": [\"\", \"\", \"\", \"\"]"),
            "{json}"
        );
        assert!(
            json.contains("\"curr_bed_type\": \"High Temp Plate\""),
            "{json}"
        );
        let empty = Project {
            filaments: Vec::new(),
            ..p
        };
        assert!(model_configs(&objs, Some(&empty)).is_empty());
    }
}
