//! The design's first part is grounded; dragging a free part moves it (#2804).
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, command: &str, p: Value) -> Value {
    s.execute(command, &p).unwrap_or_else(|e| panic!("{command} {p}: {e}"))
}

/// A new top-level part holding a 10 mm cube at `corner` (activates the design first, so the
/// part goes into it): (component, occurrence).
fn part(s: &mut Session, name: &str, corner: [f64; 3]) -> (u64, u64) {
    run(s, "component.activate", json!({"component": "root"}));
    let c = run(s, "component.create", json!({"name": name}));
    run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    run(s, "component.activate", json!({"component": "root"}));
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
}

fn grounded(s: &Session, occurrence: u64) -> bool {
    s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().grounded
}

/// Where the placement `path` puts its origin, in world coordinates (pending moves included).
fn origin(s: &Session, path: &[u64]) -> [f64; 3] {
    let w = s.occurrence_placement(path).unwrap().world;
    [w[3][0], w[3][1], w[3][2]]
}

fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9), "{a:?} != {b:?}");
}

#[test]
fn the_first_top_level_part_is_grounded_and_later_parts_and_copies_are_free() {
    let mut s = Session::default();
    let (a, first) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    let created = s.doc.occurrences.iter().find(|o| o.id == first).cloned().unwrap();
    assert!(created.grounded, "the first part is grounded");
    let (_, second) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    assert!(!grounded(&s, second), "a later part starts free");
    let instance = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [0, 20, 0]}))["occurrence"].as_u64().unwrap();
    assert!(!grounded(&s, instance), "Paste (Instance) of the grounded part is free");
    let copy = run(&mut s, "component.paste_new", json!({"component": a, "translate": [0, 40, 0]}));
    let copy = s.doc.occurrence_of(copy["component"].as_u64().unwrap()).unwrap().id;
    assert!(!grounded(&s, copy), "Paste New of the grounded part is free");
    // A part made inside another one is placed in it, not in the design: free.
    run(&mut s, "component.activate", json!({"component": a}));
    let nested = run(&mut s, "component.create", json!({"name": "Inner"}))["occurrence"].as_u64().unwrap();
    assert!(!grounded(&s, nested));
    // Several parts may be grounded, or none.
    run(&mut s, "occurrence.ground", json!({"occurrence": second, "grounded": true}));
    assert!(grounded(&s, first) && grounded(&s, second));
    for o in [first, second] {
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": false}));
    }
    assert!(!s.doc.occurrences.iter().any(|o| o.grounded));
}

#[test]
fn components_from_bodies_ground_only_the_first_part() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "One"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Two", "operation": "new"}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["One", "Two"]}));
    let occurrence = |i: usize| s.doc.occurrence_of(made["components"][i]["component"].as_u64().unwrap()).unwrap().id;
    let (one, two) = (occurrence(0), occurrence(1));
    assert!(grounded(&s, one) && !grounded(&s, two));
}

#[test]
fn ungrounded_designs_stay_ungrounded_through_new_parts_and_reopening() {
    let mut s = Session::default();
    let (_, first) = part(&mut s, "A", [0.0, 0.0, 0.0]);
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": false}));
    let (_, second) = part(&mut s, "B", [20.0, 0.0, 0.0]);
    assert!(!grounded(&s, first) && !grounded(&s, second), "a part added later grounds nothing");
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(!back.occurrences.iter().any(|o| o.grounded), "opening a design grounds nothing");
    // With every part gone, the next one is the design's first part again.
    for c in ["A", "B"] {
        run(&mut s, "component.delete", json!({"component": c}));
    }
    let (_, again) = part(&mut s, "C", [0.0, 0.0, 0.0]);
    assert!(grounded(&s, again));
}

#[test]
fn dragging_moves_a_free_part_by_the_grabbed_point_in_one_undo_step() {
    let mut s = Session::default();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    let undo = s.undo.len();
    let r = run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [25, 5, 10], "point": [35, 10, 10]}));
    assert_eq!(r["moved"], json!([free]));
    near(origin(&s, &[free]), [10.0, 5.0, 0.0]);
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.undo.last().map(|u| u.label.as_str()), Some("Drag Occurrence"));
    // Saved and opened again, it is where it was dragged.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let t = back.occurrences.iter().find(|o| o.id == free).unwrap().transform;
    near([t[3][0], t[3][1], t[3][2]], [10.0, 5.0, 0.0]);
    run(&mut s, "edit.undo", json!({}));
    near(origin(&s, &[free]), [0.0, 0.0, 0.0]);
    // A grounded part stays where it is.
    let e = s.execute("occurrence.drag", &json!({"occurrence": base, "at": [0, 0, 0], "point": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("grounded"), "{e}");
    near(origin(&s, &[base]), [0.0, 0.0, 0.0]);
    assert!(steps(&s).is_empty(), "a refused drag records no step");
}

#[test]
fn a_drag_captures_its_part_and_leaves_other_pending_moves_pending() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, a) = part(&mut s, "A", [20.0, 0.0, 0.0]);
    let (_, b) = part(&mut s, "B", [40.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": a, "translate": [0, 7, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 9, 0], "capture": false}));
    run(&mut s, "occurrence.drag", json!({"occurrence": a, "at": [0, 0, 0], "point": [3, 0, 0]}));
    assert!(!s.pending_moves.contains_key(&a), "the dragged part's position is captured");
    let t = s.doc.occurrences.iter().find(|o| o.id == a).unwrap().transform;
    near([t[3][0], t[3][1], t[3][2]], [3.0, 7.0, 0.0]);
    assert!(s.pending_moves.contains_key(&b), "another part's move stays pending");
    near(origin(&s, &[b]), [0.0, 9.0, 0.0]);
    let moved: Vec<String> = ["3 mm", "7 mm", "0"].map(String::from).into();
    assert_eq!(steps(&s), vec![vec![(a, moved)]], "the step holds the dragged part's whole move and nothing of B");
    run(&mut s, "edit.undo", json!({}));
    near(origin(&s, &[a]), [0.0, 7.0, 0.0]);
    assert!(s.pending_moves.contains_key(&a), "undo gives the pending move back");
}

#[test]
fn dragging_uses_the_exact_path_of_a_repeated_placement() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (asm, first) = part(&mut s, "Asm", [0.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": first, "axis": [0, 0, 1], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": asm}));
    let leaf = run(&mut s, "component.create", json!({"name": "Leaf"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    // The second instance of the assembly moves alone.
    run(&mut s, "occurrence.drag", json!({"path": [second], "at": [100, 0, 0], "point": [100, 30, 0]}));
    near(origin(&s, &[second]), [100.0, 30.0, 0.0]);
    near(origin(&s, &[first]), [0.0, 0.0, 0.0]);
    // Its leaf, a definition shared by both instances, moves in world X through that path's
    // rotated frame, and so in both.
    let before = origin(&s, &[first, leaf]);
    run(&mut s, "occurrence.drag", json!({"path": [second, leaf], "at": [100, 30, 0], "point": [110, 30, 0]}));
    near(origin(&s, &[second, leaf]), [110.0, 30.0, 0.0]);
    near(origin(&s, &[first, leaf]), [before[0] + 10.0, before[1], before[2]]);
    // The leaf alone, without the path of the instance it is in, is ambiguous.
    let e = s.execute("occurrence.drag", &json!({"occurrence": leaf, "at": [0, 0, 0], "point": [1, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("path"), "{e}");
}

#[test]
fn joints_hold_a_part_to_something_grounded_and_carry_a_free_chain_along() {
    let mut s = Session::default();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, arm) = part(&mut s, "Arm", [0.0, 0.0, 10.0]);
    let at = |o: u64, z: f64| json!({"occurrence": o, "point": [0, 0, z], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(base, 10.0), "b": at(arm, 10.0), "flip": true, "name": "Hinge"}));
    let e = s.execute("occurrence.drag", &json!({"occurrence": arm, "at": [0, 0, 0], "point": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("grounded") && e.contains("Hinge"), "{e}");
    // Two parts jointed to each other and to nothing grounded move together.
    let (_, x) = part(&mut s, "X", [50.0, 0.0, 0.0]);
    let (_, y) = part(&mut s, "Y", [50.0, 0.0, 10.0]);
    run(&mut s, "joint.create", json!({"type": "rigid", "a": at(x, 10.0), "b": at(y, 10.0), "flip": true, "name": "Weld"}));
    let (x0, y0) = (origin(&s, &[x]), origin(&s, &[y]));
    let r = run(&mut s, "occurrence.drag", json!({"occurrence": y, "at": [0, 0, 0], "point": [0, 25, 0]}));
    assert_eq!(r["moved"].as_array().map(Vec::len), Some(2), "{r}");
    near(origin(&s, &[x]), [x0[0], x0[1] + 25.0, x0[2]]);
    near(origin(&s, &[y]), [y0[0], y0[1] + 25.0, y0[2]]);
    // Grabbed by the other member, the chain's next drag adds to the same step.
    run(&mut s, "occurrence.drag", json!({"occurrence": x, "at": [0, 0, 0], "point": [5, 0, 0], "step": r["feature"]}));
    let steps = steps(&s);
    assert_eq!(steps.len(), 1, "one step moves the whole chain: {steps:?}");
    assert_eq!(steps[0].iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![y, x]);
    near(origin(&s, &[y]), [y0[0] + 5.0, y0[1] + 25.0, y0[2]]);
    assert_eq!(run(&mut s, "joint.solve", json!({}))["conflicts"], json!([]));
    near(origin(&s, &[x]), [x0[0] + 5.0, x0[1] + 25.0, x0[2]]);
    // Suppressed, the joint holds nothing.
    run(&mut s, "joint.edit", json!({"joint": "Hinge", "suppressed": true}));
    run(&mut s, "occurrence.drag", json!({"occurrence": arm, "at": [0, 0, 0], "point": [5, 0, 0]}));
}

/// The Capture Position steps in the timeline: each one's moves as (occurrence, translate text).
fn steps(s: &Session) -> Vec<Vec<(u64, Vec<String>)>> {
    s.doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => {
                Some(moves.iter().map(|m| (m.occurrence, m.translate.iter().map(|e| e.as_str().to_string()).collect())).collect())
            }
            _ => None,
        })
        .collect()
}

fn mm(x: f64) -> Vec<String> {
    vec![format!("{x} mm"), "0".into(), "0".into()]
}

/// Ref, a 20 mm box at the origin (in the root, or in a grounded part `Base` placed once), and
/// a free part `Part` whose sketch closes the square (0,0)-(20,20) on Ref's projected corner,
/// extruded 5 mm into `Plate`: (session, Part's occurrence).
fn plate_beside_box(source_in_part: bool) -> (Session, u64) {
    let mut s = Session::default();
    if source_in_part {
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    }
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Ref"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [20, 20, 20], "body": "Ref"}]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    (s, part)
}

/// The plate is whole (2000 mm³, every feature built) and spans x `x0`..`x0 + 20`.
fn assert_plate(s: &mut Session, x0: f64, what: &str) {
    assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())), "{what}: a feature failed");
    let volume = run(s, "inspect.measure", json!({"bodies": ["Plate"]}))["total"]["volume_mm3"].as_f64().unwrap();
    let b = s.world_state().unwrap().body("Plate").unwrap().body.exact_bounds().unwrap();
    assert!(
        (volume - 2000.0).abs() < 1e-6 && (b.min.x - x0).abs() < 1e-6 && (b.max.x - x0 - 20.0).abs() < 1e-6,
        "{what}: {volume} mm³, x {}..{}",
        b.min.x,
        b.max.x
    );
}

/// #22837, #22606: a drag records a Capture Position step, so the sketch drawn on another body's
/// projected corner keeps its shape, whether that body is in the root or in a grounded part placed
/// once. A second drag of the same part adds to that step, and undo takes each drag back.
#[test]
fn a_drag_records_one_step_that_keeps_earlier_sketches_and_a_second_drag_adds_to_it() {
    for source_in_part in [false, true] {
        let (mut s, part) = plate_beside_box(source_in_part);
        let r = run(&mut s, "occurrence.drag", json!({"occurrence": part, "at": [10, 10, 5], "point": [10.0 + 1e-12, 10, 5]}));
        assert!(r.get("feature").is_none() && steps(&s).is_empty(), "rounding noise is no move: {r}");
        let r = run(&mut s, "occurrence.drag", json!({"occurrence": part, "at": [10, 10, 5], "point": [20, 10, 5]}));
        assert_eq!(steps(&s), vec![vec![(part, mm(10.0))]]);
        let feature = s.doc.features.iter().find(|f| f.name.starts_with("CapturePosition")).map(|f| f.id);
        assert_eq!(r["feature"].as_u64(), feature, "{r}");
        let r = run(&mut s, "occurrence.drag", json!({"occurrence": part, "at": [20, 10, 5], "point": [30, 10, 5], "step": feature}));
        assert_eq!(r["feature"].as_u64(), feature, "the second drag adds to the same step: {r}");
        assert_eq!(steps(&s), vec![vec![(part, mm(20.0))]]);
        assert_plate(&mut s, 20.0, "two drags");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(steps(&s), vec![vec![(part, mm(10.0))]]);
        assert_plate(&mut s, 10.0, "undo of the second drag");
        run(&mut s, "edit.undo", json!({}));
        assert!(steps(&s).is_empty());
        assert_plate(&mut s, 0.0, "undo of the first drag");
    }
}

/// A drag adds to the step it is given (`step`, the `feature` an earlier drag answered) and to no
/// other: a read-only command between two drags changes nothing; a drag without it, or given a
/// step that is not just before the marker or that moves another part, gets a new step. A step
/// undo put back as it was, or redo put back, is just before the marker again and takes the drag.
#[test]
fn a_drag_adds_only_to_the_step_it_is_given() {
    let (mut s, part) = plate_beside_box(false);
    let other = run(&mut s, "component.create", json!({"name": "Other", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let drag = |s: &mut Session, occurrence: u64, by: f64, step: Option<u64>| {
        run(s, "occurrence.drag", json!({"occurrence": occurrence, "at": [0, 0, 0], "point": [by, 0, 0], "step": step}))["feature"].as_u64()
    };
    let first = drag(&mut s, part, 10.0, None);
    run(&mut s, "document.revision", json!({}));
    run(&mut s, "assembly.bom", json!({}));
    assert_eq!(drag(&mut s, part, 5.0, first), first);
    assert_eq!(steps(&s), vec![vec![(part, mm(15.0))]]);
    // Undo puts the step back as it was before that drag, still just before the marker.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(drag(&mut s, part, 5.0, first), first);
    assert_eq!(steps(&s), vec![vec![(part, mm(15.0))]]);
    let second = drag(&mut s, part, 1.0, None);
    assert_ne!(second, first, "without `step`, a new step");
    drag(&mut s, other, 3.0, second);
    drag(&mut s, part, 1.0, first);
    let back = s.doc.features.last().map(|f| f.id);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(drag(&mut s, part, 2.0, back), back);
    assert_eq!(steps(&s), vec![vec![(part, mm(15.0))], vec![(part, mm(1.0))], vec![(other, mm(3.0))], vec![(part, mm(3.0))]]);
    assert_plate(&mut s, 19.0, "four steps");
}

/// An exploded view is only shown: a drag while it is shown keeps its offset out of the step.
#[test]
fn a_drag_in_an_exploded_view_records_only_the_drag() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": free, "translate": [0, 0, 30]}]}));
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    near(origin(&s, &[free]), [0.0, 0.0, 30.0]);
    run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [25, 5, 40], "point": [25, 10, 40]}));
    assert_eq!(steps(&s), vec![vec![(free, vec!["0".into(), "5 mm".into(), "0".into()])]]);
}

/// In a design that already holds a step (Move/Copy with Capture All Positions), the plate still
/// keeps its shape after a drag (on main the drag shifted the step's base). A drag given the
/// dialog's step adds to it when it is written as plain numbers; a step typed with a parameter
/// stays as typed and the drag gets a new step.
#[test]
fn a_drag_after_a_dialog_move_keeps_the_plate() {
    let (mut s, part) = plate_beside_box(false);
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [10, 0, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    assert_plate(&mut s, 10.0, "the dialog move");
    let dialog = s.doc.features.last().map(|f| f.id);
    run(&mut s, "occurrence.drag", json!({"occurrence": part, "at": [20, 10, 5], "point": [30, 10, 5], "step": dialog}));
    assert_eq!(steps(&s), vec![vec![(part, mm(20.0))]]);
    assert_plate(&mut s, 20.0, "a drag after it");
    run(&mut s, "parameters.add", json!({"name": "shift", "expression": "5 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": ["shift", 0, 0], "capture": false}));
    run(&mut s, "component.capture_position", json!({}));
    assert_plate(&mut s, 25.0, "a move by a parameter");
    let typed = s.doc.features.last().map(|f| f.id);
    run(&mut s, "occurrence.drag", json!({"occurrence": part, "at": [30, 10, 5], "point": [35, 10, 5], "step": typed}));
    assert_eq!(steps(&s).len(), 3, "{:?}", steps(&s));
    assert_eq!(steps(&s)[1], vec![(part, vec!["shift".to_string(), "0".into(), "0".into()])]);
    assert_plate(&mut s, 30.0, "a drag after a move by a parameter");
}

/// A pending move that turns the part goes into the first frame's step, and the frames after it
/// add to that step: one step for the drag.
#[test]
fn a_drag_of_a_part_with_a_pending_turn_keeps_one_step() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": free, "axis": [0, 0, 1], "angle": "90 deg", "capture": false}));
    let start = origin(&s, &[free]);
    let mut step = Value::Null;
    for (from, to) in [(0.0, 4.0), (4.0, 10.0)] {
        step = run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [0, from, 0], "point": [0, to, 0], "step": step}))["feature"].clone();
    }
    assert_eq!(steps(&s).len(), 1, "{:?}", steps(&s));
    near(origin(&s, &[free]), [start[0], start[1] + 10.0, start[2]]);
    let turned = s.doc.occurrences.iter().find(|o| o.id == free).unwrap().transform;
    assert!(turned[0][1].abs() > 0.99, "the turn is kept: {turned:?}");
}

/// Two drags whose sum is past the placement range: the second gets its own step, so the replay
/// puts the part where it was dragged.
#[test]
fn drags_that_sum_past_the_range_get_two_steps() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let far = run(&mut s, "component.create", json!({"name": "Far"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": far, "translate": [-9e8, 0, 0]}));
    let mut step = Value::Null;
    for (from, to) in [(-9e8, 0.0), (0.0, 9e8)] {
        step = run(&mut s, "occurrence.drag", json!({"occurrence": far, "at": [from, 0, 0], "point": [to, 0, 0], "step": step}))["feature"].clone();
    }
    assert_eq!(steps(&s).len(), 2, "{:?}", steps(&s));
    run(&mut s, "timeline.compute_all", json!({}));
    near(origin(&s, &[far]), [9e8, 0.0, 0.0]);
}

/// A part dragged and then jointed to a grounded part follows the joint when its driving
/// parameter changes.
#[test]
fn a_dragged_part_follows_a_joint_made_after_the_drag() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, slide) = part(&mut s, "Slide", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.drag", json!({"occurrence": slide, "at": [0, 0, 0], "point": [0, 15, 0]}));
    assert_eq!(steps(&s).len(), 1);
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 20, 0]}, "name": "Rail"}));
    run(&mut s, "parameters.add", json!({"name": "lift", "expression": "5 mm"}));
    run(&mut s, "joint.edit", json!({"joint": "Rail", "offset": "lift"}));
    let before = origin(&s, &[slide]);
    run(&mut s, "parameters.change", json!({"name": "lift", "expression": "15 mm"}));
    near(origin(&s, &[slide]), [before[0], before[1], before[2] + 10.0]);
}

#[test]
fn a_drag_keeps_an_earlier_projection_and_a_world_move_follows_it() {
    // A drag is a timeline step: the root sketch before it keeps the edge where it was drawn.
    // A scripted move writes the placement and the projection follows it, as before.
    let build = || {
        let mut s = Session::default();
        part(&mut s, "Base", [0.0, 0.0, 0.0]);
        let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.project", json!({"refs": [{"edge": [25, 0, 0]}]}));
        run(&mut s, "sketch.finish", json!({}));
        (s, free)
    };
    let (mut dragged, free) = build();
    let (mut moved, _) = build();
    let shown = |s: &Session| format!("{:?}", s.world_state().unwrap().sketches.iter().map(|k| &k.sketch.points).collect::<Vec<_>>());
    let drawn = shown(&dragged);
    run(&mut dragged, "occurrence.drag", json!({"occurrence": free, "at": [25, 0, 0], "point": [25, 15, 0]}));
    run(&mut moved, "occurrence.move", json!({"occurrence": free, "space": "world", "translate": [0, 15, 0]}));
    near(origin(&dragged, &[free]), origin(&moved, &[free]));
    assert_eq!(shown(&dragged), drawn);
    assert_ne!(shown(&moved), drawn);
}

#[test]
fn bad_drag_parameters_are_refused() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    for p in [
        json!({}),
        json!({"occurrence": free}),
        json!({"occurrence": free, "at": [0, 0, 0]}),
        json!({"occurrence": free, "at": [0, 0, 0], "point": [1e300, 0, 0]}),
        json!({"occurrence": free, "at": [0, 0, "x"], "point": [0, 0, 0]}),
        json!({"path": [], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"path": [free, free], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"path": [999_999], "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"occurrence": "nothing", "at": [0, 0, 0], "point": [1, 0, 0]}),
        json!({"occurrence": free, "at": [0, 0, 0], "point": [1, 0, 0], "step": "x"}),
    ] {
        assert!(s.execute("occurrence.drag", &p).is_err(), "{p}");
    }
    near(origin(&s, &[free]), [0.0, 0.0, 0.0]);
}

#[test]
fn moving_a_grounded_part_needs_saying_so_and_it_stays_grounded() {
    let mut s = Session::default();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let e = s.execute("occurrence.move", &json!({"occurrence": base, "translate": [5, 0, 0]})).unwrap_err().to_string();
    assert!(e.contains("is grounded") && e.contains("occurrence.ground"), "{e}");
    run(&mut s, "occurrence.move", json!({"occurrence": base, "translate": [5, 0, 0], "move_grounded": true}));
    near(origin(&s, &[base]), [5.0, 0.0, 0.0]);
    assert!(grounded(&s, base));
}

/// The solver uses definitions' first paths; a drag through a rotated instance must carry
/// that local change to its jointed peers, including peers that are themselves shared.
#[test]
fn shared_joint_chains_follow_the_selected_frame_and_survive_solving() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let asm = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let first = asm["occurrence"].as_u64().unwrap();
    let a = run(&mut s, "component.create", json!({"name": "A"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
    run(&mut s, "component.activate", json!({"component": asm["component"]}));
    let b = run(&mut s, "component.create", json!({"name": "B"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "revolute", "a": at(a), "b": at(b), "flip": true}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "angle": std::f64::consts::FRAC_PI_2, "origin": [100, 0, 0]}));
    run(&mut s, "occurrence.ground", json!({"occurrence": first, "grounded": true}));
    let undo = s.undo.len();
    let before = s.doc.to_json();
    let values = s.doc.assembly.joints[0].values.clone();
    // Drag the non-root side, through the second assembly's rotated frame.
    run(&mut s, "occurrence.drag", json!({"path": [second, b], "at": [100, 0, 0], "point": [110, 0, 0]}));
    near(origin(&s, &[second, a]), [110.0, 0.0, 0.0]);
    near(origin(&s, &[second, b]), [110.0, 0.0, 0.0]);
    near(origin(&s, &[first, a]), [0.0, -10.0, 0.0]);
    near(origin(&s, &[first, b]), [0.0, -10.0, 0.0]);
    let dragged = s.doc.to_json();
    let solution = run(&mut s, "joint.solve", json!({}));
    assert_eq!(solution["conflicts"], json!([]));
    assert_eq!(s.doc.to_json(), dragged, "solving preserves the dragged pose");
    assert_eq!(s.doc.assembly.joints[0].values, values);
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_unique_part_can_drag_a_chain_through_a_shared_peer() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, free) = part(&mut s, "Free", [20.0, 0.0, 0.0]);
    let asm = run(&mut s, "component.create", json!({"name": "Assembly"}));
    let first = asm["occurrence"].as_u64().unwrap();
    let peer = run(&mut s, "component.create", json!({"name": "Peer"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let at = |o| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
    run(&mut s, "joint.create", json!({"type": "rigid", "a": at(free), "b": at(peer), "flip": true}));
    run(&mut s, "occurrence.drag", json!({"occurrence": free, "at": [0, 0, 0], "point": [0, 15, 0]}));
    near(origin(&s, &[free]), [0.0, 15.0, 0.0]);
    near(origin(&s, &[first, peer]), [0.0, 15.0, 0.0]);
    near(origin(&s, &[second, peer]), [100.0, 15.0, 0.0]);
    let before = s.doc.to_json();
    run(&mut s, "joint.solve", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #11723: Move Occurrence on a part that rigid joints hold to something grounded is put back by
/// the joint solve after it. The move still succeeds, but its reply says it was put back, gives
/// where the part is, and names the joint. A free chain follows the move, as before, and says
/// nothing.
#[test]
fn a_move_its_joints_undo_says_so() {
    let setups: [(&str, fn(&mut Session, u64, u64, u64)); 4] = [
        ("free chain", |_, _, _, _| {}),
        ("plate held to base", |s, base, plate, _| {
            run(s, "joint.as_built", json!({"type": "rigid", "a": base, "b": plate, "name": "Mount"}));
        }),
        ("motor held to base", |s, base, _, motor| {
            run(s, "joint.as_built", json!({"type": "rigid", "a": base, "b": motor, "name": "Mount"}));
        }),
        ("motor grounded", |s, _, _, motor| {
            run(s, "occurrence.ground", json!({"occurrence": motor, "grounded": true}));
        }),
    ];
    for (case, setup) in setups {
        let mut s = Session::default();
        let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
        let (_, plate) = part(&mut s, "Plate", [20.0, 0.0, 0.0]);
        let (_, motor) = part(&mut s, "Motor", [20.0, 0.0, 10.0]);
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": plate, "b": motor, "name": "Bolted"}));
        setup(&mut s, base, plate, motor);
        let (plate_at, motor_at) = (origin(&s, &[plate]), origin(&s, &[motor]));
        let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "space": "world", "translate": [0, 0, 30]}));
        let reply_at = [r["transform"][3][0].as_f64().unwrap(), r["transform"][3][1].as_f64().unwrap(), r["transform"][3][2].as_f64().unwrap()];
        near(reply_at, origin(&s, &[plate]));
        if case == "free chain" {
            near(origin(&s, &[plate]), [plate_at[0], plate_at[1], plate_at[2] + 30.0]);
            near(origin(&s, &[motor]), [motor_at[0], motor_at[1], motor_at[2] + 30.0]);
            assert!(r.get("reverted").is_none() && r.get("warning").is_none(), "{case}: {r}");
            continue;
        }
        near(origin(&s, &[plate]), plate_at);
        assert_eq!(r["reverted"], json!(true), "{case}: {r}");
        let warning = r["warning"].as_str().unwrap_or_default();
        let holder = if case == "motor grounded" { "Bolted" } else { "Mount" };
        assert!(warning.contains(holder) && warning.contains("joint.reach") && warning.contains("joint.edit"), "{case}: {warning}");
    }
}

/// #11723: a part inside an assembly placed twice has no path of its own. When its joints put it
/// back, the warning still names the joint that holds it.
#[test]
fn a_move_its_joints_undo_names_the_joint_in_a_repeated_assembly() {
    let mut s = Session::default();
    let (_, base) = part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let arm = run(&mut s, "component.create", json!({"name": "Arm"}));
    let (arm_component, arm_at) = (arm["component"].as_u64().unwrap(), arm["occurrence"].as_u64().unwrap());
    run(&mut s, "component.activate", json!({"component": arm_component}));
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": base, "b": plate, "name": "Mount"}));
    run(&mut s, "occurrence.copy", json!({"occurrence": arm_at, "translate": [0, 50, 0]}));
    let r = run(&mut s, "occurrence.move", json!({"occurrence": plate, "translate": [0, 0, 30]}));
    assert_eq!(r["reverted"], json!(true), "{r}");
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Mount"), "the warning names the joint: {warning}");
}

/// #8197: `file.insert_step` names a component `cap` and its occurrence `cap:1`; a script that
/// gives the component's name to an occurrence command gets that one occurrence.
#[test]
fn an_occurrence_command_takes_the_name_of_a_component_with_one_occurrence() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (_, cap) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.move", json!({"occurrence": "cap", "translate": [0, 10, 0]}));
    near(origin(&s, &[cap]), [0.0, 10.0, 0.0]);
}

#[test]
fn a_component_with_several_occurrences_is_refused_by_name_and_the_error_lists_them() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (component, first) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    run(&mut s, "occurrence.copy", json!({"component": "cap", "translate": [0, 30, 0]}));
    let names: Vec<String> = s.doc.occurrences.iter().filter(|o| o.component == component).map(|o| o.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let e = s.execute("occurrence.move", &json!({"occurrence": "cap", "translate": [0, 10, 0]})).unwrap_err().to_string();
    assert!(e.contains("no occurrence `cap`") && names.iter().all(|n| e.contains(&format!("`{n}`"))), "{e}");
    near(origin(&s, &[first]), [0.0, 0.0, 0.0]);
}

#[test]
fn an_unknown_name_or_a_number_that_is_no_occurrence_stays_a_plain_refusal() {
    let mut s = Session::default();
    part(&mut s, "Base", [0.0, 0.0, 0.0]);
    let (component, _) = part(&mut s, "cap", [20.0, 0.0, 0.0]);
    let missing = 90_000 + component;
    for (given, want) in [(json!("nothing"), "no occurrence `nothing`"), (json!(missing), &format!("no occurrence `{missing}`"))] {
        let e = s.execute("occurrence.move", &json!({"occurrence": given, "translate": [0, 10, 0]})).unwrap_err().to_string();
        assert!(e.ends_with(want), "{e}");
    }
}
