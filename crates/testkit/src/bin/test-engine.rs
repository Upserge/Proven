//! The background process, but impatient, so that tests can see it leave by itself. It lets in windows
//! from any folder, because the tests are not next to it, unless `TEST_WINDOWS` names one.
fn main() {
    #[cfg(unix)]
    if std::env::args_os().nth(1).is_some_and(|a| a == proven_link::shell::TELL) {
        assert!(proven_link::shell::tell(std::io::stdout()));
        return;
    }
    let home = proven_link::home().unwrap();
    proven_engine::serve(
        &home,
        std::time::Duration::from_secs(3),
        std::env::var_os("TEST_WINDOWS").map(Into::into),
    )
    .unwrap();
}
