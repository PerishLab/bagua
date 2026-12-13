use super::{Input, keeper};

#[test]
fn partial() {
    let mut input = Input::default();
    input.push(b"legacy".to_vec(), false);
    input.push(b"write".to_vec(), true);

    assert_eq!(input.front(true), Some(&b"legacy"[..]));
    assert_eq!(input.complete(6), None);
    assert_eq!(input.front(true), None);
    assert_eq!(input.front(false), Some(&b"write"[..]));
    assert_eq!(input.complete(2), Some(keeper::Event::Written(2)));
    assert_eq!(input.front(false), Some(&b"ite"[..]));
    assert_eq!(input.complete(3), Some(keeper::Event::Written(3)));
    assert_eq!(input.front(false), None);
}

#[test]
fn replacement() {
    let mut input = Input::default();
    input.push(b"old".to_vec(), true);
    assert_eq!(input.complete(1), Some(keeper::Event::Written(1)));

    input.detach();
    assert!(!input.receipts());
    input.push(b"new".to_vec(), true);
    assert!(input.receipts());
    assert_eq!(input.front(true), Some(&b"ld"[..]));
    assert_eq!(input.complete(2), None);
    assert_eq!(input.complete(3), Some(keeper::Event::Written(3)));
}

#[test]
fn capacity() {
    let mut input = Input::default();
    input.push(vec![0; keeper::LIMIT], false);
    assert!(input.full());
    assert_eq!(input.complete(keeper::LIMIT - 1), None);
    assert!(input.full());
    assert_eq!(input.complete(1), None);
    assert!(!input.full());

    for _ in 0..1024 {
        input.push(vec![0], false);
    }
    assert!(input.full());
    assert_eq!(input.complete(1), None);
    assert!(!input.full());
}
