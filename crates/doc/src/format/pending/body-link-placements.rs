//! A link in a part's sketch may save `body_placements` when it projects an edge, face, vertex or
//! whole body of the root or of a part placed once (`[{component, author, placement}]`): where
//! that body's component stood relative to the sketch's part (`author`) when the link was made.
//! The body's own shape stays live, but moving either part no longer reshapes the sketch (#22837,
//! #22606). A frame is kept and read only in a sketch whose plane reads no model geometry and
//! whose 3D curves are held to no model plane, and only while the sketch is still in `author` and
//! the body still in `component`. A design saved before this gets the frame its file holds as it
//! opens, which is where its sketches were last built: one per link, for the component that owns
//! the body at the sketch's place in the timeline. A link whose body has no owner in the file, is
//! the sketch's own part's, or is in a part placed more than once, and every link of a design
//! with a capture timeline (Capture Position), stays live. The last release opens a design that
//! has the field with a newer-format warning, reads its links live and keeps the field.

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
    for _ in 0..=crate::MAX_PLACEMENT_DEPTH {
        let Some(&(parent, transform)) = first_of.get(&c) else { return Some(m) };
        m = crate::mat_mul(&transform, &m);
        c = parent;
    }
    None
}

/// Whether `component` and every component above it has exactly one placement.
fn placed_once(mut component: u64, first_of: &HashMap<u64, (u64, Mat)>, count: &HashMap<u64, usize>) -> bool {
    for _ in 0..=crate::MAX_PLACEMENT_DEPTH {
        if component == 0 {
            return true;
        }
        let Some(&(parent, _)) = first_of.get(&component).filter(|_| count.get(&component) == Some(&1)) else { return false };
        component = parent;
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

/// The component that owns body `name` just before feature `before`, as the file says: the one it
/// was moved to (`body_components`), else the last Body Transfer before it, else the component of
/// the feature that made it.
fn owner(v: &Value, name: &str, before: usize) -> Option<u64> {
    if let Some(c) = v.pointer("/body_components").and_then(|m| m.get(name)).and_then(Value::as_u64) {
        return Some(c);
    }
    let features = v.get("features").and_then(Value::as_array)?;
    let names = |f: &Value, key: &str| f.get(key).and_then(Value::as_array).is_some_and(|list| list.iter().any(|n| n.as_str() == Some(name)));
    let mut found = None;
    for f in features.iter().take(before) {
        let component = f.get("component").and_then(Value::as_u64).unwrap_or(0);
        match f.get("type").and_then(Value::as_str) {
            Some("body_transfer") if names(f, "bodies") => found = f.get("to").and_then(Value::as_u64),
            _ if found.is_none() && names(f, "body_names") => found = Some(component),
            _ => {}
        }
    }
    found
}

/// One frame as the file writes it, or `None` (the link stays live) when it is not a placement.
fn pin(component: u64, author: u64, placement: Mat) -> Option<Value> {
    crate::is_placement(&placement).then(|| json!([{"component": component, "author": author, "placement": placement}]))
}

/// Whether a sketch keeps body frames, read from its JSON ([`crate::project::sketch_keeps_body_frames`]).
fn keeps_frames(feature: &Value) -> bool {
    let plane = feature.get("plane").and_then(|p| serde_json::from_value::<crate::PlaneRef>(p.clone()).ok());
    let wires = match feature.pointer("/sketch/wire_constraints") {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(list) => serde_json::from_value::<Vec<solidcraft_sketch::WireConstraint>>(list.clone()).ok(),
    };
    matches!((plane, wires), (Some(plane), Some(wires)) if crate::project::sketch_keeps_body_frames(&plane, &wires))
}

/// Whether the design has a capture timeline: its sketches are built at earlier placements than
/// the ones the file holds ([`crate::Document::has_capture_position_timeline`]).
fn capture_timeline(v: &Value) -> bool {
    let list = |key: &str| v.pointer(key).and_then(Value::as_array).into_iter().flatten();
    list("/occurrences").any(|o| o.get("base_transform").is_some_and(|b| !b.is_null()))
        || list("/assembly/joints").any(|j| j.get("base_values").is_some_and(|b| !b.is_null()))
        || list("/features").any(|f| f.get("type").and_then(Value::as_str) == Some("capture_position"))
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
    if !sketches || capture_timeline(v) {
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
    let mut count: HashMap<u64, usize> = HashMap::with_capacity(occurrences.len());
    let mut by_id: HashMap<u64, &Occurrence> = HashMap::with_capacity(occurrences.len());
    for o in &occurrences {
        first_of.entry(o.component).or_insert((o.parent, o.transform));
        *count.entry(o.component).or_default() += 1;
        by_id.insert(o.id, o);
    }
    // Every frame each eligible link gets, worked out before anything is written.
    let mut plan: Vec<(usize, usize, Value)> = Vec::new();
    for (fi, feature) in v.get("features").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let own = feature.get("component").and_then(Value::as_u64).unwrap_or(0);
        if feature.get("type").and_then(Value::as_str) != Some("sketch") || own == 0 || !keeps_frames(feature) {
            continue;
        }
        let Some(own_world) = world(own, &first_of) else { continue };
        let Some(inverse) = crate::mat_inverse(&own_world) else { continue };
        for (li, link) in feature.pointer("/sketch/links").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let flag = |key: &str| link.get(key).and_then(Value::as_bool).unwrap_or(false);
            let source = link.get("source").and_then(|source| serde_json::from_value::<solidcraft_sketch::LinkSource>(source.clone()).ok());
            let Some(name) = source.as_ref().and_then(|source| source.pinnable_body()) else { continue };
            if flag("frozen") || flag("auto_face") || link.get("body_placements").is_some() {
                continue;
            }
            let pins = match link.get("placement").filter(|p| !p.is_null()) {
                // A root body, read through its (empty) source path from the author's path.
                Some(placement) => {
                    let source = placement.get("source").and_then(Value::as_array);
                    let author = placement.get("author").and_then(Value::as_array);
                    source
                        .filter(|s| s.is_empty())
                        .and(author)
                        .and_then(|path| path_frame(path, own, &by_id))
                        .and_then(|frame| crate::mat_inverse(&frame))
                        .and_then(|m| pin(0, own, m))
                }
                // No placement path: the body's owner, when the file names one and it is placed once.
                None => owner(v, name, fi)
                    .filter(|c| *c != own && placed_once(*c, &first_of, &count))
                    .and_then(|c| world(c, &first_of).and_then(|w| pin(c, own, crate::mat_mul(&inverse, &w)))),
            };
            if let Some(pins) = pins {
                plan.push((fi, li, pins));
            }
        }
    }
    if plan.len() > MAX_TOTAL_BODY_PLACEMENTS {
        return Ok(());
    }
    for (fi, li, pins) in plan {
        if let Some(link) = v.pointer_mut(&format!("/features/{fi}/sketch/links/{li}")).and_then(Value::as_object_mut) {
            link.insert("body_placements".into(), pins);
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

    fn link(body: &str, extra: Value) -> Value {
        let mut link = json!({"id": "j1", "kind": "project", "source": {"type": "vertex", "body": body, "at": [20, 20, 20]}});
        link.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        link
    }

    fn xy() -> Value {
        json!({"type": "origin", "name": "XY"})
    }

    /// `Root` (a root body), `Ref` in Ref placed once at the origin, `Own` in Part, Part placed at
    /// (10, 0, 0), then one sketch in Part (feature 3).
    fn design(plane: Value, links: Vec<Value>) -> Value {
        json!({
            "components": [{"id": 1, "name": "Ref", "parent": 0}, {"id": 2, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 3, "component": 1, "parent": 0, "name": "Ref:1", "transform": translate(0.0, 0.0, 0.0)},
                {"id": 4, "component": 2, "parent": 0, "name": "Part:1", "transform": translate(10.0, 0.0, 0.0)}
            ],
            "features": [
                {"type": "box", "component": 0, "body_names": ["Root"]},
                {"type": "box", "component": 1, "body_names": ["Ref"]},
                {"type": "box", "component": 2, "body_names": ["Own"]},
                {"type": "sketch", "component": 2, "plane": plane, "sketch": {"links": links}}
            ]
        })
    }

    fn pins(v: &Value, link: usize) -> &Value {
        &v["features"][3]["sketch"]["links"][link]["body_placements"]
    }

    #[test]
    fn older_links_keep_the_one_frame_their_file_holds() {
        let links = vec![link("Root", json!({"placement": {"source": [], "author": [4]}})), link("Ref", json!({})), link("Root", json!({}))];
        let mut v = design(xy(), links);
        super::step(&mut v).unwrap();
        // A root body by its path, a part's body and a root body without a path: one frame each.
        for (i, component) in [(0, 0), (1, 1), (2, 0)] {
            assert_eq!(pins(&v, i), &json!([{"component": component, "author": 2, "placement": translate(-10.0, 0.0, 0.0)}]), "link {i}");
        }
        let read: solidcraft_sketch::Link = serde_json::from_value(v["features"][3]["sketch"]["links"][1].clone()).unwrap();
        assert_eq!(read.body_placements.len(), 1);
        // A body moved to Ref before the sketch is Ref's.
        let mut moved = design(xy(), vec![link("Own", json!({}))]);
        moved["features"].as_array_mut().unwrap().insert(3, json!({"type": "body_transfer", "bodies": ["Own"], "from": 2, "to": 1}));
        moved["features"].as_array_mut().unwrap().swap(3, 4);
        moved["features"].as_array_mut().unwrap().swap(3, 4);
        super::step(&mut moved).unwrap();
        assert_eq!(moved["features"][4]["sketch"]["links"][0]["body_placements"][0]["component"], json!(1));
    }

    #[test]
    fn links_that_read_live_get_no_frames() {
        let kept = json!([{"component": 1, "author": 2, "placement": translate(1.0, 0.0, 0.0)}]);
        let links = vec![
            link("Ref", json!({"placement": {"source": [3], "author": [4]}})),
            link("Ref", json!({"frozen": true})),
            link("Ref", json!({"auto_face": true})),
            link("Ref", json!({"body_placements": kept})),
            json!({"id": "j5", "kind": "project", "source": {"type": "sketch_point", "sketch": 9, "point": "p1"}}),
            json!({"id": "j6", "kind": "project", "source": {"type": "intersection", "a": link("Ref", json!({}))["source"], "b": link("Ref", json!({}))["source"]}}),
            link("Root", json!({"placement": {"source": [], "author": [3]}})),
            link("Own", json!({})),
            link("Nobody", json!({})),
        ];
        let mut v = design(xy(), links);
        super::step(&mut v).unwrap();
        for i in [0, 1, 2, 4, 5, 6, 7, 8] {
            assert_eq!(pins(&v, i), &Value::Null, "link {i}");
        }
        assert_eq!(pins(&v, 3), &kept);
        let three_points = json!({"type": "three_points", "a": {"vertex": [0, 0, 0]}, "b": {"vertex": [1, 0, 0]}, "c": {"vertex": [0, 1, 0]}});
        let face = json!({"type": "face", "plane": {"origin": [0, 0, 0], "x": [1, 0, 0], "y": [0, 1, 0]}, "at": [0, 0, 0]});
        for plane in [face.clone(), json!({"type": "offset", "base": face, "distance": "2 mm"}), three_points] {
            let mut read_live = design(plane, vec![link("Ref", json!({}))]);
            super::step(&mut read_live).unwrap();
            assert_eq!(pins(&read_live, 0), &Value::Null);
        }
        // A part placed twice, a root sketch and a design with a capture timeline.
        let mut twice = design(xy(), vec![link("Ref", json!({}))]);
        twice["occurrences"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": 5, "component": 1, "parent": 0, "name": "Ref:2", "transform": translate(0.0, 0.0, 0.0)}));
        let mut root = design(xy(), vec![link("Ref", json!({}))]);
        root["features"][3]["component"] = json!(0);
        let mut captured = design(xy(), vec![link("Ref", json!({}))]);
        captured["features"].as_array_mut().unwrap().push(json!({"type": "capture_position"}));
        for mut v in [twice, root, captured] {
            super::step(&mut v).unwrap();
            assert_eq!(pins(&v, 0), &Value::Null);
        }
    }

    #[test]
    fn fifty_parts_and_two_thousand_links_each_get_one_frame() {
        let components: Vec<Value> = (1..=50u64).map(|id| json!({"id": id, "name": format!("C{id}"), "parent": 0})).collect();
        let occurrences: Vec<Value> = (1..=50u64)
            .map(|id| json!({"id": 100 + id, "component": id, "parent": 0, "name": format!("C{id}:1"), "transform": translate(0.0, 0.0, 0.0)}))
            .collect();
        let links: Vec<Value> = (0..2100)
            .map(|i| json!({"id": format!("j{i}"), "kind": "project", "source": {"type": "vertex", "body": "Ref", "at": [0, 0, 0]}}))
            .collect();
        let mut v = json!({"components": components, "occurrences": occurrences, "features": [
            {"type": "box", "component": 2, "body_names": ["Ref"]},
            {"type": "sketch", "component": 1, "plane": xy(), "sketch": {"links": links}}
        ]});
        super::step(&mut v).unwrap();
        let links = v["features"][1]["sketch"]["links"].as_array().unwrap();
        assert!(links.iter().all(|l| l["body_placements"].as_array().is_some_and(|p| p.len() == 1)));
    }

    #[test]
    fn deep_cyclic_and_far_apart_placements_leave_links_live_and_open() {
        // 64 levels deep: the design opens and the link keeps its frame.
        let mut deep = design(xy(), vec![link("Ref", json!({}))]);
        let occurrences = deep["occurrences"].as_array_mut().unwrap();
        occurrences[0]["parent"] = json!(100);
        for level in 0..63u64 {
            let parent = if level == 62 { 0 } else { 101 + level };
            occurrences.push(json!({"id": 1000 + level, "component": 100 + level, "parent": parent, "name": format!("L{level}:1"), "transform": translate(0.0, 0.0, 0.0)}));
        }
        super::step(&mut deep).unwrap();
        assert_eq!(pins(&deep, 0)[0]["component"], json!(1));
        // A cycle and a frame past the placement range: no frame, and no refusal.
        let mut cyclic = design(xy(), vec![link("Ref", json!({}))]);
        cyclic["occurrences"][0]["parent"] = json!(2);
        cyclic["occurrences"][1]["parent"] = json!(1);
        let mut far = design(xy(), vec![link("Ref", json!({}))]);
        far["occurrences"][0]["transform"] = json!(translate(9e8, 0.0, 0.0));
        far["occurrences"][1]["transform"] = json!(translate(-9e8, 0.0, 0.0));
        for mut v in [cyclic, far] {
            super::step(&mut v).unwrap();
            assert_eq!(pins(&v, 0), &Value::Null);
        }
    }
}
