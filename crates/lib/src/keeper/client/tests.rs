use super::*;
use crate::keeper::{Runner, ring::CAPACITY};
use std::os::unix::net::UnixStream;

fn pair() -> (Client, Pipe) {
    let (client, server) = UnixStream::pair().unwrap();
    let client = Client {
        path: PathBuf::new(),
        instance: [0; 16],
        pipe: Pipe::stream(client).unwrap(),
        binary: true,
        output: VecDeque::new(),
        more: false,
        eof: false,
        exit: None,
        fault: None,
        retiring: false,
        encoded: 0,
        describing: false,
        context: None,
    };
    (client, Pipe::stream(server).unwrap())
}

#[test]
fn retiring() {
    let (mut client, mut server) = pair();
    client.output.resize(CAPACITY, 0);
    client.retire().unwrap();
    assert_eq!(server.next().unwrap(), Some(keeper::Request::Terminate));

    for _ in 0..17 {
        server.output(&[0; 32]).unwrap();
    }
    server.send(&keeper::Event::Eof).unwrap();
    let exited = keeper::Exit {
        code: Some(7),
        signal: None,
    };
    server.send(&keeper::Event::Exit(exited)).unwrap();
    assert!(server.flush().unwrap());

    assert_eq!(client.observe().unwrap(), None);
    assert!(client.buffered(false));
    assert!(client.output.is_empty());
    assert_eq!(client.observe().unwrap(), Some(exit(exited)));
    assert!(client.eof);
    assert!(client.output.is_empty());
    assert!(!client.buffered(false));
}

#[test]
fn paused() {
    let (mut client, _server) = pair();
    client.output.push_back(1);
    let process = Runner::Kept(client);
    let mut events = Vec::new();
    assert!(!process.events(&mut events, false, false));
    assert_eq!(events.len(), 1);
    assert!(process.events(&mut Vec::new(), false, true));
}

#[test]
fn framing() {
    let (mut client, mut server) = pair();
    server.output(b"raw-bytes").unwrap();
    assert!(server.flush().unwrap());
    let mut buf = [0u8; 32];
    assert_eq!(client.read(&mut buf).unwrap(), Transfer::Bytes(9));
    assert_eq!(&buf[..9], b"raw-bytes");
    assert_eq!(client.encoded(), 15);

    client.binary = false;
    client.write(b"hi").unwrap();
    assert_eq!(
        server.next::<keeper::Request>().unwrap(),
        Some(keeper::Request::Input(b"hi".to_vec()))
    );
    server
        .legacy(&keeper::Event::Output(b"legacy".to_vec()))
        .unwrap();
    assert!(server.flush().unwrap());
    assert_eq!(client.read(&mut buf).unwrap(), Transfer::Bytes(6));
    assert_eq!(&buf[..6], b"legacy");
}
