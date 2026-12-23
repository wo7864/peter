use super::*;

const TODAY: &str = "2026-12-23";
const TOMORROW: &str = "2026-12-24";

fn create(title: &str, due: Option<&str>) -> Change {
    Change::Create {
        title: title.into(),
        category: "운동".into(),
        next: " 10분 걷기 ".into(),
        due: due.map(str::to_owned),
        target: None,
    }
}

fn apply(book: &mut Book, change: Change) -> Result<(), Failure> {
    let revision = book.revision;
    book.apply(
        Update {
            revision,
            date: TODAY.into(),
            change,
        },
        TODAY,
        i64::from(revision),
    )
}

#[test]
fn picks_one_and_expires_manual_choices_at_midnight() {
    let mut book = Book::default();
    apply(&mut book, create("A", None)).unwrap();
    apply(&mut book, create("B", Some(TOMORROW))).unwrap();
    apply(&mut book, create("C", Some(TODAY))).unwrap();
    let pick = |book: &Book, date: &str| book.pick(date).map(|(goal, pin)| (goal.id, pin));
    assert_eq!(pick(&book, TODAY), Some((3, false)));
    apply(&mut book, Change::Defer { id: 3 }).unwrap();
    assert_eq!(pick(&book, TODAY), Some((2, false)));
    apply(&mut book, Change::Pin { id: 1 }).unwrap();
    assert_eq!(pick(&book, TODAY), Some((1, true)));
    assert_eq!(pick(&book, TOMORROW), Some((3, false)));
    apply(&mut book, Change::Pin { id: 3 }).unwrap();
    assert_eq!(pick(&book, TODAY), Some((3, true)));
    apply(&mut book, Change::Unpin { id: 3 }).unwrap();
    assert_eq!(pick(&book, TODAY), Some((3, false)));
    let old = Update {
        revision: book.revision,
        date: TODAY.into(),
        change: Change::Pin { id: 2 },
    };
    assert_eq!(book.apply(old, TOMORROW, 10), Err(CONFLICT));
}

#[test]
fn records_each_step_once_and_keeps_only_recent_history() {
    let mut book = Book::default();
    apply(&mut book, create("A", None)).unwrap();
    apply(&mut book, create("B", None)).unwrap();
    for i in 0..RECENT + 1 {
        apply(
            &mut book,
            Change::Advance {
                id: 1,
                next: format!("{i}분 걷기"),
                defer: false,
            },
        )
        .unwrap();
        assert_eq!(book.pick(TODAY).unwrap().0.id, 2);
    }
    apply(&mut book, Change::Pin { id: 1 }).unwrap();
    apply(&mut book, Change::Finish { id: 1 }).unwrap();
    assert_eq!(book.pinned, None);
    assert_eq!(apply(&mut book, Change::Finish { id: 1 }), Err(CONFLICT));
    let goal = &book.goals[0];
    assert_eq!(goal.steps as usize, RECENT + 2);
    assert_eq!(goal.history.len(), RECENT);
    assert_eq!(goal.history[0].text, format!("{RECENT}분 걷기"));
    apply(
        &mut book,
        Change::Reopen {
            id: 1,
            next: "다시 걷기".into(),
        },
    )
    .unwrap();
    assert!(book.goals[0].finished_at.is_none());
    assert_eq!(book.goals[0].history.len(), RECENT);
    apply(&mut book, Change::Delete { id: 1 }).unwrap();
    assert_eq!(book.goals.len(), 1);
    assert_eq!(apply(&mut book, Change::Pin { id: 1 }), Err(CONFLICT));
}

#[test]
fn undo_restores_the_oldest_retained_step_and_ignores_wrong_ids() {
    let mut book = Book::default();
    apply(&mut book, create("A", None)).unwrap();
    apply(&mut book, create("B", None)).unwrap();
    for i in 0..RECENT {
        apply(
            &mut book,
            Change::Advance {
                id: 1,
                next: format!("행동 {i}"),
                defer: false,
            },
        )
        .unwrap();
    }
    let before = serde_json::to_value(&book.goals[0]).unwrap();
    apply(&mut book, Change::Finish { id: 1 }).unwrap();
    assert_eq!(apply(&mut book, Change::Undo { id: 2 }), Err(CONFLICT));
    apply(&mut book, Change::Undo { id: 1 }).unwrap();
    assert_eq!(serde_json::to_value(&book.goals[0]).unwrap(), before);
}

#[test]
fn rejects_invalid_text_and_dates_before_committing() {
    let mut book = Book::default();
    for invalid in [
        create("  ", None),
        create("A\nB", None),
        create(&"한".repeat(81), None),
        create("A", Some("2026-02-29")),
        create("B", Some("26-12-23")),
    ] {
        assert_eq!(
            apply(&mut book, invalid).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(book.revision, 0);
    apply(&mut book, create(&"한".repeat(80), Some("2028-02-29"))).unwrap();
    assert!(
        apply(
            &mut book,
            Change::Advance {
                id: 1,
                next: " ".into(),
                defer: true
            }
        )
        .is_err()
    );
    assert_eq!(book.goals[0].steps, 0);
    assert_eq!(book.goals[0].next, "10분 걷기");
    assert_eq!(book.revision, 1);
}

#[test]
fn a_count_is_optional_and_only_explicit_completion_finishes_a_goal() {
    let mut book = Book::default();
    let counted = |target| Change::Create {
        title: "걷기".into(),
        category: String::new(),
        next: "산책".into(),
        target: Some(target),
        due: None,
    };
    for target in [0, 10_000] {
        assert_eq!(
            apply(&mut book, counted(target)).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
    }
    apply(&mut book, counted(1)).unwrap();
    apply(&mut book, Change::Pin { id: 1 }).unwrap();
    apply(
        &mut book,
        Change::Advance {
            id: 1,
            next: "산책".into(),
            defer: true,
        },
    )
    .unwrap();
    assert_eq!(book.goals[0].steps, 1);
    assert!(book.goals[0].finished_at.is_none());
    assert!(book.pick(TODAY).is_none());
    assert!(book.pick(TOMORROW).is_some());
    apply(&mut book, Change::Undo { id: 1 }).unwrap();
    assert_eq!(book.goals[0].steps, 0);
    assert!(book.pick(TODAY).unwrap().1);
    assert_eq!(apply(&mut book, Change::Undo { id: 1 }), Err(CONFLICT));
    apply(&mut book, Change::Complete { id: 1 }).unwrap();
    assert_eq!(book.goals[0].steps, 0);
    assert!(book.goals[0].finished_at.is_some());
    apply(&mut book, Change::Undo { id: 1 }).unwrap();
    assert_eq!(book.goals[0].next, "산책");
    apply(&mut book, Change::Finish { id: 1 }).unwrap();
    assert_eq!(book.goals[0].steps, 1);
    apply(
        &mut book,
        Change::Reopen {
            id: 1,
            next: "새 행동".into(),
        },
    )
    .unwrap();
    assert_eq!(apply(&mut book, Change::Undo { id: 1 }), Err(CONFLICT));
    assert_eq!(book.goals[0].next, "새 행동");
}

#[test]
fn concurrent_writers_recheck_disk_and_never_replace_corrupt_data() {
    let dir = std::env::temp_dir().join(format!(
        "peter-goals-{}-{}",
        std::process::id(),
        Local::now().timestamp_micros()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("brief.goals.json");
    let date = day(Local::now().date_naive());
    let write = || {
        commit(
            &path,
            Update {
                date: date.clone(),
                revision: 0,
                change: create("첫 목표", None),
            },
        )
    };
    std::thread::scope(|scope| {
        let a = scope.spawn(write);
        let b = scope.spawn(write);
        let results = [a.join().unwrap(), b.join().unwrap()];
        assert_eq!(results.iter().filter(|value| value.is_ok()).count(), 1);
        assert_eq!(results.into_iter().find_map(Result::err), Some(CONFLICT));
    });
    let saved = read(&path).unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(saved.goals[0].title, "첫 목표");
    let current = focus(&dir.join("brief.json"), Local::now().date_naive())
        .unwrap()
        .unwrap();
    assert_eq!(current.next, "10분 걷기");
    for broken in ["{", "{}", r#"{"revision":0,"goals":[],"new_format":true}"#] {
        fs::write(&path, broken).unwrap();
        assert_eq!(write().err(), Some(READ_ERROR));
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
    }
    fs::remove_file(path.with_extension("lock")).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
