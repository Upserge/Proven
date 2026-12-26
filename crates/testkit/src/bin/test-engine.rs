//! The background process, but impatient, so that tests can see it leave by itself.
fn main() {
    let home = proven_link::home().unwrap();
    proven_engine::serve(&home, std::time::Duration::from_secs(3)).unwrap();
}
