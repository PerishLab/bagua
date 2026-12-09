use super::*;
use crate::keeper::{Runner, ring::CAPACITY};
use std::os::unix::net::UnixStream;

fn pair() -> (Client, Pipe) {
    let (client, server) = UnixStream::pair().unwrap();
    let client = Client {
        path: PathBuf::new(),
        instance: [0; 16],
        pipe: Pipe::stream(client).unwrap(),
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
        server.send(&keeper::Event::Output(vec![0; 32])).unwrap();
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
