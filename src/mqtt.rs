//! A small MQTT 3.1.1 client: connect (with a "last will"), publish, subscribe and
//! read incoming messages. Enough to talk to Home Assistant's broker (Mosquitto)
//! on the home network. Plain TCP (port 1883); no encryption.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub struct Client {
    stream: TcpStream,
    next_id: u16,
}

pub struct Will<'a> {
    pub topic: &'a str,
    pub payload: &'a str,
    pub retain: bool,
}

fn put_len(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s);
}

fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut p = vec![first];
    put_len(&mut p, body.len());
    p.extend_from_slice(body);
    p
}

/// The CONNECT packet.
pub fn connect_packet(client_id: &str, user: &str, pass: &str, keepalive: u16, will: Option<&Will>) -> Vec<u8> {
    let mut b = vec![];
    put_str(&mut b, b"MQTT");
    b.push(4); // version 3.1.1
    let mut flags = 0x02u8; // clean session
    if let Some(w) = will {
        flags |= 0x04;
        if w.retain {
            flags |= 0x20;
        }
    }
    if !user.is_empty() {
        flags |= 0x80;
        if !pass.is_empty() {
            flags |= 0x40;
        }
    }
    b.push(flags);
    b.extend_from_slice(&keepalive.to_be_bytes());
    put_str(&mut b, client_id.as_bytes());
    if let Some(w) = will {
        put_str(&mut b, w.topic.as_bytes());
        put_str(&mut b, w.payload.as_bytes());
    }
    if !user.is_empty() {
        put_str(&mut b, user.as_bytes());
        if !pass.is_empty() {
            put_str(&mut b, pass.as_bytes());
        }
    }
    packet(0x10, &b)
}

/// A PUBLISH packet at QoS 0.
pub fn publish_packet(topic: &str, payload: &[u8], retain: bool) -> Vec<u8> {
    let mut b = vec![];
    put_str(&mut b, topic.as_bytes());
    b.extend_from_slice(payload);
    packet(0x30 | if retain { 1 } else { 0 }, &b)
}

/// Plain words for the broker's refusal codes.
fn refused(code: u8) -> String {
    match code {
        1 => "the broker doesn't speak this MQTT version".into(),
        2 => "the broker refused this client name".into(),
        3 => "the broker isn't available right now".into(),
        4 => "wrong user name or password".into(),
        5 => "not allowed: check the user name and password (Home Assistant's Mosquitto add-on needs a Home Assistant user)".into(),
        c => format!("the broker refused the connection (code {})", c),
    }
}

impl Client {
    pub fn connect(host: &str, port: u16, client_id: &str, user: &str, pass: &str, will: Option<&Will>) -> Result<Client, String> {
        let addr = (host.trim(), port)
            .to_socket_addrs()
            .map_err(|e| format!("couldn't find {}: {}", host, e))?
            .next()
            .ok_or_else(|| format!("couldn't find {}", host))?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("couldn't reach {}:{} ({})", host, port, e))?;
        stream.set_nodelay(true).ok();
        stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
        let mut c = Client { stream, next_id: 1 };
        c.send(&connect_packet(client_id, user, pass, 60, will))?;
        c.stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let (kind, body) = c.read_packet().map_err(|e| format!("no answer from the broker ({})", e))?;
        if kind >> 4 != 2 || body.len() < 2 {
            return Err("that isn't an MQTT broker".into());
        }
        if body[1] != 0 {
            return Err(refused(body[1]));
        }
        Ok(c)
    }

    fn send(&mut self, p: &[u8]) -> Result<(), String> {
        self.stream.write_all(p).map_err(|e| format!("connection lost ({})", e))
    }

    pub fn publish(&mut self, topic: &str, payload: &str, retain: bool) -> Result<(), String> {
        self.send(&publish_packet(topic, payload.as_bytes(), retain))
    }

    pub fn subscribe(&mut self, topics: &[&str]) -> Result<(), String> {
        let mut b = vec![];
        b.extend_from_slice(&self.next_id.to_be_bytes());
        self.next_id = self.next_id.wrapping_add(1).max(1);
        for t in topics {
            put_str(&mut b, t.as_bytes());
            b.push(0);
        }
        self.send(&packet(0x82, &b))
    }

    pub fn ping(&mut self) -> Result<(), String> {
        self.send(&[0xC0, 0x00])
    }

    pub fn disconnect(mut self) {
        let _ = self.send(&[0xE0, 0x00]);
    }

    /// One whole packet (blocking up to the read timeout for its first byte).
    fn read_packet(&mut self) -> std::io::Result<(u8, Vec<u8>)> {
        let mut first = [0u8; 1];
        self.stream.read_exact(&mut first)?;
        // the rest arrives right behind it
        let old = self.stream.read_timeout().ok().flatten();
        self.stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let r = (|| {
            let mut len = 0usize;
            let mut mult = 1usize;
            for _ in 0..4 {
                let mut b = [0u8; 1];
                self.stream.read_exact(&mut b)?;
                len += (b[0] & 0x7F) as usize * mult;
                if b[0] & 0x80 == 0 {
                    break;
                }
                mult *= 128;
            }
            let mut body = vec![0u8; len];
            self.stream.read_exact(&mut body)?;
            Ok((first[0], body))
        })();
        self.stream.set_read_timeout(old).ok();
        r
    }

    /// Wait up to `wait` for a message on a subscribed topic. Ok(None) = nothing arrived.
    pub fn poll(&mut self, wait: Duration) -> Result<Option<(String, String)>, String> {
        self.stream.set_read_timeout(Some(wait)).ok();
        match self.read_packet() {
            Ok((kind, body)) => {
                if kind >> 4 == 3 && body.len() >= 2 {
                    let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
                    if body.len() < 2 + tl {
                        return Ok(None);
                    }
                    let topic = String::from_utf8_lossy(&body[2..2 + tl]).to_string();
                    let qos = (kind >> 1) & 3;
                    let start = 2 + tl + if qos > 0 { 2 } else { 0 };
                    let payload = String::from_utf8_lossy(body.get(start..).unwrap_or(&[])).to_string();
                    return Ok(Some((topic, payload)));
                }
                Ok(None) // SUBACK, PINGRESP...
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(format!("connection lost ({})", e)),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A tiny broker for tests: accepts one client, answers CONNECT, records what's published,
    /// and sends `to_client` messages after the subscription.
    pub fn fake_broker(to_client: Vec<(String, String)>) -> (u16, Arc<Mutex<Vec<(String, String, bool)>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let got: Arc<Mutex<Vec<(String, String, bool)>>> = Default::default();
        let g = got.clone();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let read = |s: &mut TcpStream| -> Option<(u8, Vec<u8>)> {
                let mut h = [0u8; 1];
                s.read_exact(&mut h).ok()?;
                let (mut len, mut mult) = (0usize, 1usize);
                loop {
                    let mut b = [0u8; 1];
                    s.read_exact(&mut b).ok()?;
                    len += (b[0] & 0x7F) as usize * mult;
                    if b[0] & 0x80 == 0 {
                        break;
                    }
                    mult *= 128;
                }
                let mut body = vec![0u8; len];
                s.read_exact(&mut body).ok()?;
                Some((h[0], body))
            };
            while let Some((h, body)) = read(&mut s) {
                match h >> 4 {
                    1 => {
                        s.write_all(&[0x20, 0x02, 0x00, 0x00]).unwrap();
                    }
                    3 => {
                        let tl = u16::from_be_bytes([body[0], body[1]]) as usize;
                        let topic = String::from_utf8_lossy(&body[2..2 + tl]).to_string();
                        let payload = String::from_utf8_lossy(&body[2 + tl..]).to_string();
                        g.lock().unwrap().push((topic, payload, h & 1 == 1));
                    }
                    8 => {
                        s.write_all(&[0x90, 0x03, body[0], body[1], 0x00]).unwrap();
                        for (t, p) in &to_client {
                            s.write_all(&publish_packet(t, p.as_bytes(), false)).unwrap();
                        }
                    }
                    12 => {
                        s.write_all(&[0xD0, 0x00]).unwrap();
                    }
                    14 => break,
                    _ => {}
                }
            }
        });
        (port, got)
    }

    #[test]
    fn packets_are_well_formed() {
        let p = connect_packet("hnw", "user", "pw", 60, Some(&Will { topic: "a/status", payload: "offline", retain: true }));
        assert_eq!(p[0], 0x10);
        assert_eq!(&p[4..8], b"MQTT");
        assert_eq!(p[9], 0x02 | 0x04 | 0x20 | 0x80 | 0x40);
        let big = publish_packet("t", &vec![b'x'; 300], true);
        assert_eq!(big[0], 0x31);
        assert_eq!((big[1], big[2]), (0x80 | (303 % 128) as u8, (303 / 128) as u8));
    }

    #[test]
    fn talks_to_a_broker() {
        let (port, got) = fake_broker(vec![("cmd/check".into(), "PRESS".into())]);
        let mut c = Client::connect("127.0.0.1", port, "hnw-test", "", "", None).unwrap();
        c.publish("homenet/x", "hello", true).unwrap();
        c.subscribe(&["cmd/#"]).unwrap();
        let mut msg = None;
        for _ in 0..20 {
            if let Some(m) = c.poll(Duration::from_millis(100)).unwrap() {
                msg = Some(m);
                break;
            }
        }
        assert_eq!(msg, Some(("cmd/check".to_string(), "PRESS".to_string())));
        c.ping().unwrap();
        c.disconnect();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(got.lock().unwrap()[0], ("homenet/x".to_string(), "hello".to_string(), true));
    }

    #[test]
    fn explains_refusals() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 256];
            let _ = s.read(&mut buf);
            s.write_all(&[0x20, 0x02, 0x00, 0x05]).unwrap();
        });
        let e = Client::connect("127.0.0.1", port, "x", "u", "bad", None).err().unwrap();
        assert!(e.contains("user name and password"), "{}", e);
    }
}
