//! A link in a part's sketch that is not on a face may save `body_placements` when it projects
//! an edge, face, vertex or whole body of the root or of a part placed once
//! (`[{component, author, placement}]`): where that body's component stood relative to the
//! sketch's part (`author`) when the link was made. The body's own shape stays live, but moving
//! either part no longer reshapes the sketch (#22837, #22606). A frame is read only while the
//! sketch is still in `author` and the body still in `component`. A design saved before this gets
//! the frames its file holds as it opens, which are where its sketches were last built: a link to
//! a root body gets one for the root, a link with no placement path one for every other
//! component, as `extrude-to-object-keeps-picked-placements` does. Past a total of 100 000 frames
//! the design's links stay live. The last release opens a design that has the field with a
//! newer-format warning, reads its links live and keeps the field when saving.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{DocError, Mat, Occurrence, Result};

/// Most frames written for all the links of one design: past it every link stays live.
const MAX_TOTAL_BODY_PLACEMENTS: usize = 100_000;

/// World placement of `component` through each component's first placement (as
/// [`crate::Document::component_transform`] reads it), `None` past the placement depth limit.
fn world(component: u64, first_of: &HashMap<u64, (u64, Mat)>) -> Option<Mat> {
    let mut m = crate::IDENTITY;
    let mut c = component;
    for _ in 0..crate::MAX_PLACEMENT_DEPTH {
        let Some(&(parent, transform)) = first_of.get(&c) else { return Some(m) };
        m = crate::mat_mul(&transform, &m);
        c = parent;
    }
    None
}

/// Whether a sketch plane is attached to a face (its own frames read face sketches, #10332).
fn on_face(mut plane: &Value) -> bool {
    for _ in 0..64 {
        if plane.get("type").and_then(Value::as_str) == Some("face") {
            return plane.get("anchor").is_some_and(|anchor| !anchor.is_null());
        }
        match plane.get("base") {
            Some(base) => plane = base,
            None => return false,
        }
    }
    false
}

/// The frame of the placement `path` of component `author` (`None` when it no longer places it).
fn path_frame(path: &[Value], author: u64, by_id: &HashMap<u64, &Occurrence>) -> Option<Mat> {
    let mut frame = crate::IDENTITY;
    let mut at = 0;
    for id in path.iter().take(solidcraft_sketch::MAX_PLACEMENT_PATH + 1) {
        let o = by_id.get(&id.as_u64()?).filter(|o| o.parent == at)?;
        frame = crate::mat_mul(&frame, &o.transform);
        at = o.component;
    }
    (at == author && path.len() <= solidcraft_sketch::MAX_PLACEMENT_PATH).then_some(frame)
}

pub fn step(v: &mut Value) -> Result<()> {
    let too_many = |key: &str, max: usize| v.get(key).and_then(Value::as_array).is_some_and(|list| list.len() > max);
    if too_many("features", crate::document::MAX_FEATURES) || too_many("occurrences", crate::assembly::MAX_OCCURRENCES) {
        return Err(DocError::Invalid("document too large".into()));
    }
    // Nothing to do without a part's sketch with links (no placement is walked for it).
    let sketches = v.get("features").and_then(Value::as_array).into_iter().flatten().any(|f| {
        f.get("type").and_then(Value::as_str) == Some("sketch")
            && f.get("component").and_then(Value::as_u64).unwrap_or(0) != 0
            && f.pointer("/sketch/links").and_then(Value::as_array).is_some_and(|links| !links.is_empty())
    });
    if !sketches {
        return Ok(());
    }
    let occurrences: Vec<Occurrence> = match v.get("occurrences").cloned() {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => match serde_json::from_value(value) {
            Ok(occurrences) => occurrences,
            Err(_) => return Ok(()),
        },
    };
    let mut first_of: HashMap<u64, (u64, Mat)> = HashMap::with_capacity(occurrences.len());
    let mut by_id: HashMap<u64, &Occurrence> = HashMap::with_capacity(occurrences.len());
    for o in &occurrences {
        first_of.entry(o.component).or_insert((o.parent, o.transform));
        by_id.insert(o.id, o);
    }
    let mut components: Vec<u64> = first_of.keys().copied().chain([0]).collect();
    components.sort_unstable();
    components.dedup();
    let mut worlds: HashMap<u64, Mat> = HashMap::with_capacity(components.len());
    for &c in &components {
        worlds.insert(c, world(c, &first_of).ok_or_else(crate::assembly::too_many_placements)?);
    }
    // Every frame each eligible link gets, worked out before anything is written.
    let mut plan: Vec<(usize, usize, Vec<Value>)> = Vec::new();
    let mut total = 0usize;
    for (fi, feature) in v.get("features").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let own = feature.get("component").and_then(Value::as_u64).unwrap_or(0);
        if feature.get("type").and_then(Value::as_str) != Some("sketch") || own == 0 || feature.get("plane").is_some_and(on_face) {
            continue;
        }
        let Some(inverse) = worlds.get(&own).and_then(crate::mat_inverse) else { continue };
        for (li, link) in feature.pointer("/sketch/links").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let flag = |key: &str| link.get(key).and_then(Value::as_bool).unwrap_or(false);
            let pinnable = link
                .get("source")
                .and_then(|source| serde_json::from_value::<solidcraft_sketch::LinkSource>(source.clone()).ok())
                .is_some_and(|source| source.pinnable_body().is_some());
            if !pinnable || flag("frozen") || flag("auto_face") || link.get("body_placements").is_some() {
                continue;
            }
            let pins: Vec<Value> = match link.get("placement").filter(|p| !p.is_null()) {
                // A root body, read through its (empty) source path from the author's path.
                Some(placement) => {
                    let source = placement.get("source").and_then(Value::as_array);
                    let author = placement.get("author").and_then(Value::as_array);
                    let Some(frame) = source.filter(|s| s.is_empty()).and(author).and_then(|path| path_frame(path, own, &by_id)) else {
                        continue;
                    };
                    let Some(placement) = crate::mat_inverse(&frame) else { continue };
                    vec![json!({"component": 0, "author": own, "placement": placement})]
                }
                // A part placed once: the body may be in any other component.
                None if components.len() <= crate::project::MAX_SKETCH_PLACEMENTS => components
                    .iter()
                    .filter(|c| **c != own)
                    .map(|c| json!({"component": c, "author": own, "placement": crate::mat_mul(&inverse, &worlds[c])}))
                    .collect(),
                None => continue,
            };
            total = total.saturating_add(pins.len());
            if total > MAX_TOTAL_BODY_PLACEMENTS {
                return Ok(());
            }
            if !pins.is_empty() {
                plan.push((fi, li, pins));
            }
        }
    }
    for (fi, li, pins) in plan {
        if let Some(link) = v.pointer_mut(&format!("/features/{fi}/sketch/links/{li}")).and_then(Value::as_object_mut) {
            link.insert("body_placements".into(), Value::Array(pins));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    fn translate(x: f64, y: f64, z: f64) -> crate::Mat {
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]]
    }

    fn link(source: Value, extra: Value) -> Value {
        let mut link = json!({"id": "j1", "kind": "project", "source": source});
        link.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        link
    }

    fn vertex() -> Value {
        json!({"type": "vertex", "body": "Ref", "at": [20, 20, 20]})
    }

    /// Ref (grounded at the origin) and Part placed at (10, 0, 0), with one sketch in Part.
    fn design(plane: Value, links: Vec<Value>) -> Value {
        json!({
            "components": [{"id": 1, "name": "Ref", "parent": 0}, {"id": 2, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 3, "component": 1, "parent": 0, "name": "Ref:1", "transform": translate(0.0, 0.0, 0.0)},
                {"id": 4, "component": 2, "parent": 0, "name": "Part:1", "transform": translate(10.0, 0.0, 0.0)}
            ],
            "features": [{"type": "sketch", "component": 2, "plane": plane, "sketch": {"links": links}}]
        })
    }

    fn pins(v: &Value, link: usize) -> &Value {
        &v["features"][0]["sketch"]["links"][link]["body_placements"]
    }

    #[test]
    fn older_links_keep_the_frames_their_file_holds() {
        let root = link(vertex(), json!({"placement": {"source": [], "author": [4]}}));
        let mut v = design(json!({"type": "origin", "name": "XY"}), vec![root, link(vertex(), json!({}))]);
        super::step(&mut v).unwrap();
        // A root body: the root seen from Part:1.
        assert_eq!(pins(&v, 0), &json!([{"component": 0, "author": 2, "placement": translate(-10.0, 0.0, 0.0)}]));
        // No placement path: every other component seen from Part.
        assert_eq!(
            pins(&v, 1),
            &json!([
                {"component": 0, "author": 2, "placement": translate(-10.0, 0.0, 0.0)},
                {"component": 1, "author": 2, "placement": translate(-10.0, 0.0, 0.0)}
            ])
        );
        let read: solidcraft_sketch::Link = serde_json::from_value(v["features"][0]["sketch"]["links"][1].clone()).unwrap();
        assert_eq!(read.body_placements.len(), 2);
    }

    #[test]
    fn links_that_read_live_get_no_frames() {
        let face =
            json!({"type": "face", "plane": {"origin": [0, 0, 0], "x": [1, 0, 0], "y": [0, 1, 0]}, "at": [0, 0, 0], "anchor": {"component": 1}});
        let kept = json!([{"component": 1, "author": 2, "placement": translate(1.0, 0.0, 0.0)}]);
        let links = vec![
            link(vertex(), json!({"placement": {"source": [3], "author": [4]}})),
            link(vertex(), json!({"frozen": true})),
            link(vertex(), json!({"auto_face": true})),
            link(vertex(), json!({"body_placements": kept})),
            link(json!({"type": "sketch_point", "sketch": 9, "point": "p1"}), json!({})),
            link(json!({"type": "intersection", "a": vertex(), "b": vertex()}), json!({})),
            link(vertex(), json!({"placement": {"source": [], "author": [3]}})),
        ];
        let mut v = design(json!({"type": "origin", "name": "XY"}), links);
        super::step(&mut v).unwrap();
        for i in [0, 1, 2, 4, 5, 6] {
            assert_eq!(pins(&v, i), &Value::Null, "link {i}");
        }
        assert_eq!(pins(&v, 3), &kept);
        for plane in [face.clone(), json!({"type": "offset", "base": face, "distance": "2 mm"})] {
            let mut on_face = design(plane, vec![link(vertex(), json!({}))]);
            super::step(&mut on_face).unwrap();
            assert_eq!(pins(&on_face, 0), &Value::Null);
        }
        let mut root = design(json!({"type": "origin", "name": "XY"}), vec![link(vertex(), json!({}))]);
        root["features"][0]["component"] = json!(0);
        super::step(&mut root).unwrap();
        assert_eq!(pins(&root, 0), &Value::Null);
    }

    #[test]
    fn too_many_frames_leave_every_link_live_and_cycles_are_refused() {
        let components: Vec<Value> = (1..=999u64).map(|id| json!({"id": id, "name": format!("C{id}"), "parent": 0})).collect();
        let occurrences: Vec<Value> = (1..=999u64)
            .map(|id| json!({"id": 10_000 + id, "component": id, "parent": 0, "name": format!("C{id}:1"), "transform": translate(0.0, 0.0, 0.0)}))
            .collect();
        let links: Vec<Value> = (0..101).map(|i| json!({"id": format!("j{i}"), "kind": "project", "source": vertex()})).collect();
        let mut huge = json!({"components": components, "occurrences": occurrences,
            "features": [{"type": "sketch", "component": 1, "plane": {"type": "origin", "name": "XY"}, "sketch": {"links": links}}]});
        let before = huge.clone();
        super::step(&mut huge).unwrap();
        assert_eq!(huge, before);
        let mut cyclic = json!({"occurrences": [
            {"id": 3, "component": 1, "parent": 2, "name": "A:1", "transform": translate(0.0, 0.0, 0.0)},
            {"id": 4, "component": 2, "parent": 1, "name": "B:1", "transform": translate(0.0, 0.0, 0.0)}
        ], "features": [{"type": "sketch", "component": 1, "sketch": {"links": [{"id": "j1", "source": vertex()}]}}]});
        assert!(super::step(&mut cyclic).is_err());
    }
}
