//! Tests of `glint_platform::seeds`, kept out of the file itself: other crates' tests
//! include that file by its path, and would run these again.

use crate::common;

use glint_platform::seeds::{Rng, run, seeds};

#[test]
fn a_seed_gives_the_same_numbers_everywhere() {
    // Fixed values: a seed printed on one system replays on every other.
    let mut rng = Rng::new(1234);
    let first: Vec<u64> = (0..3).map(|_| rng.next_u64()).collect();
    let mut again = Rng::new(1234);
    let second: Vec<u64> = (0..3).map(|_| again.next_u64()).collect();
    assert_eq!(first, second);
    assert_eq!(Rng::new(0).next_u64(), 0xE220_A839_7B1D_CDAF);
    assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
    // And the choices made from them: a generator that always picks the first of what it is
    // offered would leave every random test green and testing nothing.
    let mut rng = Rng::new(1234);
    let below: Vec<usize> = (0..6).map(|_| rng.below(5)).collect();
    let between: Vec<usize> = (0..6).map(|_| rng.in_range(3..9)).collect();
    let weighted: Vec<usize> = (0..6).map(|_| rng.weighted(&[0, 2, 0, 1])).collect();
    assert_eq!(below, [0, 4, 1, 4, 4, 4]);
    assert_eq!(between, [7, 8, 6, 8, 6, 8]);
    assert_eq!(
        weighted,
        [1, 1, 3, 3, 1, 3],
        "a zero weight is never chosen"
    );
    assert_eq!(rng.below(0), 0);
    assert_eq!(rng.in_range(4..4), 4);
    assert_eq!(rng.pick::<u8>(&[]), None);
}

#[test]
fn run_plays_every_seed_and_passes_a_failure_on() {
    let expected = seeds(5);
    let mut played = Vec::new();
    run("glint-platform", "run_plays_every_seed", 5, |rng| {
        played.push(rng.clone().next_u64())
    });
    assert_eq!(played.len() as u64, expected.end - expected.start);
    let failed = std::panic::catch_unwind(|| {
        run("glint-platform", "fails", 3, |_| panic!("planted"));
    });
    assert!(failed.is_err(), "a failing seed fails the test");
}

/// GPUI's own test attribute reads `ITERATIONS` too, so a test that has both plays every seed
/// once for each of GPUI's: with the full check's 100 that is 10,000 runs, and the test never
/// ends in time.
#[test]
fn no_gpui_test_plays_seeds_of_its_own() {
    let root = common::repository_root();
    let mut found = Vec::new();
    for file in common::rust_files(&root.join("crates")) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let shown = file.strip_prefix(&root).unwrap_or(&file).display();
        found.extend(gpui_tests_with_seeds(&text).map(|name| format!("{shown}: {name}")));
    }
    assert!(
        found.is_empty(),
        "tests that count their seeds twice. Give GPUI's attribute the count (iterations = 20), \
         and take the numbers from \
         Rng::new(cx.executor().rng().random::<u64>()) (docs/ARCHITECTURE.md, \"Random tests\"):\n{}",
        found.join("\n")
    );
}

/// The first lines of the functions in `text` under GPUI's test attribute that call
/// [`run`]. A function ends at the brace in its own column, as rustfmt writes it.
fn gpui_tests_with_seeds(text: &str) -> impl Iterator<Item = &str> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let attribute = line.trim_start();
        if !["#[gpui::test", "#[gpui_kit::test"]
            .iter()
            .any(|test| attribute.starts_with(test))
        {
            continue;
        }
        let end = format!("{}}}", &line[..line.len() - attribute.len()]);
        let body = lines[at + 1..].iter().take_while(|line| **line != end);
        if body.clone().any(|line| line.contains("seeds::run(")) {
            found.extend(
                body.map(|line| line.trim())
                    .find(|line| line.contains("fn ")),
            );
        }
    }
    found.into_iter()
}

#[test]
fn a_gpui_test_with_seeds_of_its_own_is_found() {
    // The check reads this file too, so the sample does not spell the attribute out.
    let sample = "\
#[<gpui>_kit::test]
fn both(cx: &mut TestAppContext) {
    glint_platform::seeds::run(\"a\", \"both\", 2, |rng| {});
}

#[test]
fn plain() {
    seeds::run(\"a\", \"plain\", 2, |rng| {});
}

mod tests {
    #[<gpui>::test(iterations = 20)]
    fn inside(cx: &mut TestAppContext) {
        seeds::run(\"a\", \"inside\", 2, |rng| {});
    }

    #[<gpui>::test(iterations = 20)]
    fn right(cx: &mut TestAppContext) {}
}
"
    .replace("<gpui>", "gpui");
    let found: Vec<&str> = gpui_tests_with_seeds(&sample).collect();
    assert_eq!(
        found,
        [
            "fn both(cx: &mut TestAppContext) {",
            "fn inside(cx: &mut TestAppContext) {"
        ]
    );
}
