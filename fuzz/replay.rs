#[path = "exercise.rs"]
mod exercise;

#[test]
fn replays_seed_corpus_without_panics() {
    let seeds = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds");
    let mut count = 0;
    for entry in std::fs::read_dir(seeds).expect("read fuzz seed directory") {
        let path = entry.expect("read fuzz seed entry").path();
        let bytes = std::fs::read(&path).unwrap_or_else(|error| {
            panic!("read fuzz seed {}: {error}", path.display());
        });
        exercise::exercise(&bytes, drop);
        exercise::exercise(&bytes, |result| {
            if let Ok(tokens) = result {
                let _ = crate::dsc::Header::from_tokens(&tokens);
            }
        });
        count += 1;
    }
    assert!(count > 0);
}
