use super::*;
#[test]
fn a_turn_about_the_up_axis_turns_the_drawn_model_counter_clockwise() {
    let p = Placement {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0, 1.0],
        model: 0,
        flags: 0,
        distance: -1.0,
        level: 0,
        item: 0,
        ordinal: 0,
        children: 0,
        child_distance: 0.0,
        parent: -1,
        archive: 0,
        inside: 0,
        marks: 0,
        tint: 0,
        set: 0,
        room: 0,
    };
    let quarter = Placement {
        rotation: yawed(p.rotation, 90.0),
        ..p
    };
    let placed = quarter.place([1.0, 0.0, 0.0]);
    assert!(placed[0].abs() < 1e-5 && (placed[1] - 1.0).abs() < 1e-5, "{placed:?}");
    // Two steps add up, and the turn stays a unit one.
    let half = yawed(yawed(p.rotation, 90.0), 90.0);
    let back = Placement { rotation: half, ..p }.place([1.0, 0.0, 0.0]);
    assert!((back[0] + 1.0).abs() < 1e-5 && back[1].abs() < 1e-5);
    let length: f32 = half.iter().map(|v| v * v).sum();
    assert!((length - 1.0).abs() < 1e-5);
}

#[test]
fn edits_are_steps_that_can_be_taken_back_and_done_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = WorldView::new(dir.path(), dir.path());
    // Without a world open nothing changes.
    view.change(&[0], false, |edit, _| edit.deleted = true);
    assert!(view.edits.is_empty() && view.undo.is_empty());
    // The steps themselves: two placements moved as one step.
    let moved = Edit {
        position: Some([1.0, 2.0, 3.0]),
        ..Edit::default()
    };
    view.undo.push(vec![(7, Edit::default(), moved), (8, Edit::default(), moved)]);
    view.set_edit(7, moved);
    view.set_edit(8, moved);
    view.step_back();
    assert!(view.edits.is_empty() && view.redo.len() == 1);
    view.step_again();
    assert_eq!((view.edits[&7], view.edits[&8]), (moved, moved));
    assert!(view.redo.is_empty() && view.undo.len() == 1);
}

#[test]
fn edits_saved_as_patches_are_read_back_as_the_same_edits() {
    let place = |archive: u8, item: u32, ordinal: u32, inside: u32| Placement {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [1.0, 1.0],
        model: 0,
        flags: 0,
        distance: -1.0,
        level: 0,
        item,
        ordinal,
        children: 0,
        child_distance: 0.0,
        parent: -1,
        archive,
        inside,
        marks: 0,
        tint: 0,
        set: 0,
        room: 0,
    };
    // Two archives; the third placement stands in an interior and
    // has the same record numbers as the first.
    let placements = [place(0, 10, 1, 0), place(1, 20, 2, 0), place(0, 10, 1, 4)];
    let edits: HashMap<u32, Edit> = [
        (0, Edit { position: Some([1.0, 2.5, -3.0]), ..Edit::default() }),
        (1, Edit { scale: Some([2.0, 0.5]), deleted: true, ..Edit::default() }),
    ]
    .into();
    let empty = |name: &str| Patch {
        archive: name.into(),
        size: 99,
        header: 7,
        ..Patch::default()
    };
    let patches = patches_of(vec![empty("a.rpf"), empty("b.rpf")], &edits, &placements);
    let dir = tempfile::tempdir().unwrap();
    for patch in &patches {
        patch.save(dir.path()).unwrap();
    }
    let read: Vec<Patch> = ["a.rpf", "b.rpf"]
        .iter()
        .map(|name| {
            let path = Patch::path(dir.path(), Path::new(name));
            Patch::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
        })
        .collect();
    assert_eq!(read, patches);
    let mut back = edits_of(&read, &placements);
    back.sort_by_key(|e| e.0);
    let mut want: Vec<(u32, Edit)> = edits.into_iter().collect();
    want.sort_by_key(|e| e.0);
    assert_eq!(back, want);
}
