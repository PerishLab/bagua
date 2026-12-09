use super::*;

#[test]
fn readiness() {
    let state = State {
        input: 0,
        output: 0,
        incp: 0,
        outcp: 0,
        title: Vec::new(),
    };
    let mut terminal = Terminal::attach(open("NUL").unwrap(), open("NUL").unwrap(), state);
    terminal.active = false;
    assert!(terminal.resized());
    assert!(!terminal.resized());
    let record = INPUT_RECORD {
        EventType: WINDOW_BUFFER_SIZE_EVENT as u16,
        ..Default::default()
    };
    terminal.record(&record);
    assert!(terminal.resized());
    assert!(!terminal.resized());
    assert!(!terminal.ready());

    assert!(!terminal.writing());
    terminal.offer(b"frame".to_vec()).unwrap();
    assert!(terminal.writing());
    terminal.flush().unwrap();
    assert!(!terminal.writing());
    assert_eq!(terminal.metrics().bytes, 5);
}
