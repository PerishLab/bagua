use super::*;
use crate::keeper::{Runner, ring::CAPACITY};
use std::os::unix::net::UnixStream;

#[test]
fn exited() {
    let root = tempfile::tempdir().unwrap();
    let (notify, exit) = std::sync::mpsc::channel();
    notify.send(()).unwrap();
    let error = Client::connect(
        &root.path().join("absent.sock"),
        [1; 16],
        Duration::from_secs(1),
        Some(exit),
    )
    .err()
    .unwrap();
    assert!(error.message.contains("keeper exited"));
}

fn pair() -> (Client, Pipe) {
    let (client, server) = Client::paired(false);
    (client, Pipe::stream(server).unwrap())
}

impl Client {
    pub(crate) fn paired(receipt: bool) -> (Self, UnixStream) {
        let (client, server) = UnixStream::pair().unwrap();
        let client = Client {
            path: PathBuf::new(),
            instance: [0; 16],
            pipe: Pipe::stream(client).unwrap(),
            binary: true,
            input: Input::new(receipt),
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
        (client, server)
    }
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

#[test]
fn pressure() {
    for receipt in [false, true] {
        let (mut client, mut server) = pair();
        client.input = Input::new(receipt);
        for _ in 0..32 {
            client.pipe.input(&[1; pty::CHUNK], true, false).unwrap();
        }
        assert_eq!(client.write(b"abc").unwrap(), Transfer::Pending);
        assert!(!client.pipe.idle());
        for _ in 0..32 {
            assert_eq!(
                server.next().unwrap(),
                Some(keeper::Request::Input(vec![1; pty::CHUNK]))
            );
            client.observe().unwrap();
        }
        let data = b"abc".to_vec();
        let expected = if receipt {
            keeper::Request::Write(data)
        } else {
            keeper::Request::Input(data)
        };
        assert_eq!(server.next().unwrap(), Some(expected));
        if receipt {
            assert_eq!(client.write(b"abc").unwrap(), Transfer::Pending);
            server.send(&keeper::Event::Written(3)).unwrap();
            assert!(server.flush().unwrap());
            client.observe().unwrap();
        }
        assert!(client.writable());
        assert_eq!(client.write(b"abc").unwrap(), Transfer::Bytes(3));
        assert_eq!(server.next::<keeper::Request>().unwrap(), None);
    }
}

#[test]
fn invalid() {
    for count in [0, 4] {
        let (mut client, mut server) = pair();
        client.input = Input::new(true);
        assert_eq!(client.write(b"abc").unwrap(), Transfer::Pending);
        assert!(!client.writable());
        server.send(&keeper::Event::Written(count)).unwrap();
        assert!(server.flush().unwrap());
        assert!(client.write(b"abc").is_err());
        assert!(client.pipe.closed());
    }
}

#[test]
fn broken() {
    for receipt in [false, true] {
        let (mut client, server) = pair();
        client.input = Input::new(receipt);
        drop(server);
        assert_eq!(client.write(b"abc").unwrap(), Transfer::Eof);
        assert!(client.write(b"abc").is_err());
    }
}
