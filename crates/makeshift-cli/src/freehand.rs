//! `makeshift freehand STROKE.json [--source FILE] [--json] [--top N]`
//! (ADR 0005): what a stroke drawn with the Freehand tool would be written
//! as, best first. The app's "copy stroke" gives the JSON: `{"grid": 1,
//! "points": [[x, y], …]}` in sketch coordinates (mm), or just the list of
//! points.

use std::io::Read;

use makeshift_freehand::{Options, P2, recognize};
use serde_json::{Value, json};

pub fn freehand(args: &[String]) -> Result<bool, String> {
    let mut file = None;
    let mut source = String::new();
    let mut as_json = false;
    let mut top = usize::MAX;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match a.as_str() {
            "--json" => as_json = true,
            "--top" => {
                top = value(a)?
                    .parse()
                    .map_err(|_| "`--top` takes a number".to_string())?
            }
            "--source" => {
                let path = value(a)?;
                source = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
            }
            s if s.starts_with('-') && s != "-" => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err("`freehand` takes one stroke file".into());
                }
                file = Some(s.to_string());
            }
        }
    }
    let Some(file) = file else {
        return Err("no stroke file".into());
    };
    let text = if file == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("<stdin>: {e}"))?;
        s
    } else {
        std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?
    };
    let (points, grid) = parse_stroke(&text).map_err(|e| format!("{file}: {e}"))?;
    let found = recognize(&points, &Options { grid });
    let found = &found[..found.len().min(top)];
    if as_json {
        let list: Vec<Value> = found
            .iter()
            .map(|c| {
                let (outline, closed) = c.outline();
                json!({
                    "kind": c.kind,
                    "title": c.title,
                    "score": c.score,
                    "statements": c.statements(&source),
                    "outline": outline,
                    "closed": closed,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&list).unwrap_or_default()
        );
    } else if found.is_empty() {
        println!("nothing: the stroke is too short to read");
    } else {
        for (i, c) in found.iter().enumerate() {
            println!("{}. {:.2}  {}  ({})", i + 1, c.score, c.title, c.kind);
            for s in c.statements(&source) {
                println!("     {s}");
            }
        }
    }
    Ok(!found.is_empty())
}

/// `{"points": [[x, y], …], "grid": g}` or `[[x, y], …]`.
fn parse_stroke(text: &str) -> Result<(Vec<P2>, f64), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let (pts, grid) = match &v {
        Value::Array(_) => (&v, 1.0),
        Value::Object(o) => (
            o.get("points").ok_or("no `points`")?,
            o.get("grid").and_then(Value::as_f64).unwrap_or(1.0),
        ),
        _ => return Err("expected a list of points or {\"points\": …}".into()),
    };
    let points = pts
        .as_array()
        .ok_or("`points` is not a list")?
        .iter()
        .map(|p| match p.as_array().map(|a| a.as_slice()) {
            Some([x, y]) => match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => Ok([x, y]),
                _ => Err("a point is not two numbers".to_string()),
            },
            _ => Err("a point is not [x, y]".to_string()),
        })
        .collect::<Result<Vec<P2>, String>>()?;
    Ok((points, grid))
}
