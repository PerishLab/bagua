use super::*;
use rustix::process::Signal;

unsafe extern "C" {
    fn raise(signal: i32) -> i32;
}

#[test]
fn readiness() {
    let mut terminal = Terminal {
        file: File::options()
            .read(true)
            .write(true)
            .open("/dev/null")
            .unwrap(),
        output: Output::default(),
        resize: Resize::install().unwrap(),
        active: false,
    };
    assert!(terminal.resized());
    assert!(!terminal.resized());
    assert_eq!(unsafe { raise(Signal::WINCH.as_raw()) }, 0);
    assert!(terminal.resized());
    assert!(!terminal.resized());
    assert!(rustix::fs::fstat(terminal.fd()).is_ok());

    assert!(!terminal.writing());
    terminal.offer(b"frame".to_vec()).unwrap();
    assert!(terminal.writing());
    terminal.flush().unwrap();
    assert!(!terminal.writing());
    assert_eq!(terminal.metrics().bytes, 5);

    terminal.resize.restore().unwrap();
    assert!(!terminal.resized());
    assert!(Resize::install().is_ok());
}
