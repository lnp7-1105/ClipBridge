//! Synthetic transport for the opt-in loopback HTTPS contract test. The Node
//! test owns its temporary certificate and authentication. Never load identity.
use clipbridge::{Board, DeliveryGuard, Error, Transport, Upload};
use std::{cell::Cell, io::Write};
struct Pipe;
impl Transport for Pipe {
    fn request(&self, path: &str, body: &[u8]) -> Result<Vec<u8>, Error> {
        println!("{} {}", path, std::str::from_utf8(body).unwrap());
        std::io::stdout().flush().unwrap();
        let mut reply = String::new();
        std::io::stdin().read_line(&mut reply).unwrap();
        if reply.trim() == "lost" {
            Err(Error::Offline)
        } else {
            Ok(reply.into_bytes())
        }
    }
}
struct Synthetic(Cell<u32>);
impl Board for Synthetic {
    fn sequence(&self) -> u32 {
        self.0.get()
    }
    fn read(&self, _: u32) -> Result<String, Error> {
        Ok("来自电脑的测试".into())
    }
    fn write(&self, seq: u32, text: &str) -> Result<u32, Error> {
        assert!(seq == 7 && text == "来自手机的测试");
        self.0.set(8);
        Ok(8)
    }
}
fn main() {
    let board = Synthetic(Cell::new(7));
    let api = Pipe;
    let state = api.state(None).unwrap();
    let mut op = Upload::new(7, true, Some(state.epoch.clone()));
    assert_eq!(op.send(&board, &api, || false), Err(Error::Offline));
    assert!(op.send(&board, &api, || false).unwrap());
    let next = api.state(Some(&state)).unwrap();
    let mut g = DeliveryGuard::default();
    assert_eq!(
        g.receive(&board, &api, &next, 7, false, || false),
        Err(Error::Offline)
    );
    g.receive(&board, &api, &next, 8, false, || false).unwrap();
    assert_eq!(board.sequence(), 8);
    assert_eq!(api.state(None).unwrap().id, 0);
    println!("ok");
}
