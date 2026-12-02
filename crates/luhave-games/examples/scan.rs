//! Print what game detection sees right now: `cargo run -p luhave-games --example scan`.

use std::time::Instant;

fn main() -> Result<(), luhave_games::ScanError> {
    let mut classifier = luhave_games::Classifier::default();
    for a in luhave_games::scan()? {
        let front = if a.foreground { '*' } else { ' ' };
        let path = if a.path.is_some() { "" } else { " (no path)" };
        match classifier.classify(&a, &|_| None) {
            Some(g) => println!(
                "{front} GAME {}{path}: {} [{}, {:?}]",
                a.executable, g.name, g.key, g.source
            ),
            None => println!("{front}      {}{path}", a.executable),
        }
    }
    let start = Instant::now();
    for _ in 0..100 {
        let apps = luhave_games::scan()?;
        classifier.games(&apps, &|_| None);
    }
    println!("one scan: {:.2} ms", start.elapsed().as_secs_f64() * 10.0);
    Ok(())
}
