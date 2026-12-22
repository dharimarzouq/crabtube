//! Makes mpv reach YouTube over IPv4.
//!
//! YouTube can distrust a connection's IPv6 address while its IPv4 one works.
//! yt-dlp has an option for that, but its links only work from the address that
//! asked for them, and mpv has no such option. It does take a proxy, so this is
//! one, on this computer only, that passes the encrypted traffic along over
//! IPv4 without being able to read it.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(10);

/// The proxy's address, for mpv. Starts it the first time and leaves it running.
pub fn url() -> Option<String> {
    static ADDRESS: OnceLock<Option<SocketAddr>> = OnceLock::new();
    ADDRESS
        .get_or_init(|| start(443).ok())
        .map(|a| format!("http://{a}"))
}

/// Accepts connections in the background, passing them on to `port` only.
fn start(port: u16) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            thread::spawn(move || serve(client, port));
        }
    });
    Ok(address)
}

fn serve(mut client: TcpStream, port: u16) -> io::Result<()> {
    client.set_read_timeout(Some(PATIENCE))?;
    let request = read_request(&mut client)?;
    let Some(host) = wanted_host(&request, port) else {
        return client.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
    };
    let Ok(server) = connect(host, port) else {
        return client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
    };
    client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
    client.set_read_timeout(None)?;
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);

    // Both directions share the sockets. With clones, Windows sometimes loses
    // the shutdown that says one side has finished sending.
    thread::scope(|s| {
        s.spawn(|| pass(&client, &server));
        pass(&server, &client);
    });
    Ok(())
}

/// Copies until either side is done, then lets both know.
fn pass(mut from: &TcpStream, mut to: &TcpStream) {
    if io::copy(&mut from, &mut to).is_err() {
        let _ = from.shutdown(Shutdown::Both);
        let _ = to.shutdown(Shutdown::Both);
    } else {
        let _ = to.shutdown(Shutdown::Write);
    }
}

/// The request up to its blank line. The client waits for an answer before it
/// sends anything else.
fn read_request(client: &mut TcpStream) -> io::Result<String> {
    let mut request = Vec::new();
    let mut buf = [0; 1024];
    while !request.ends_with(b"\r\n\r\n") {
        let n = client.read(&mut buf)?;
        if n == 0 || request.len() > 16 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        request.extend_from_slice(&buf[..n]);
    }
    Ok(String::from_utf8_lossy(&request).into_owned())
}

/// The host in "CONNECT host:port HTTP/1.1", if it is the allowed port.
fn wanted_host(request: &str, port: u16) -> Option<&str> {
    let target = request.strip_prefix("CONNECT ")?.split(' ').next()?;
    let (host, p) = target.rsplit_once(':')?;
    (p.parse() == Ok(port)).then_some(host)
}

fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut result = Err(io::ErrorKind::AddrNotAvailable.into());
    for address in (host, port).to_socket_addrs()?.filter(SocketAddr::is_ipv4) {
        result = TcpStream::connect_timeout(&address, PATIENCE);
        if result.is_ok() {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(relay: SocketAddr, request: &str) -> (TcpStream, String) {
        let mut c = TcpStream::connect(relay).unwrap();
        c.set_read_timeout(Some(PATIENCE)).unwrap();
        c.write_all(request.as_bytes()).unwrap();
        let answer = read_request(&mut c).unwrap();
        (c, answer)
    }

    #[test]
    fn passes_both_ways_and_closes() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let echo = thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            s.write_all(got.to_uppercase().as_bytes()).unwrap();
        });
        let relay = start(port).unwrap();
        let (mut c, answer) = ask(
            relay,
            &format!("CONNECT localhost:{port} HTTP/1.1\r\nHost: x\r\n\r\n"),
        );
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        c.write_all(b"hello").unwrap();
        c.shutdown(Shutdown::Write).unwrap();
        let mut back = String::new();
        c.read_to_string(&mut back).unwrap();
        assert_eq!(back, "HELLO");
        echo.join().unwrap();
    }

    /// Like a video: requests go up and answers come down one connection.
    #[test]
    fn carries_a_conversation() {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let mut ask = [0; 4];
            while s.read_exact(&mut ask).is_ok() {
                s.write_all(&vec![ask[0]; 5_000_000]).unwrap();
            }
        });
        let relay = start(port).unwrap();
        let (mut c, answer) = ask(relay, &format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n"));
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        for n in 1..=3 {
            c.write_all(&[n; 4]).unwrap();
            let mut got = vec![0; 5_000_000];
            c.read_exact(&mut got).unwrap();
            assert!(got.iter().all(|b| *b == n));
        }
    }

    #[test]
    fn refuses_anything_else() {
        let relay = start(443).unwrap();
        for request in [
            "CONNECT localhost:22 HTTP/1.1\r\n\r\n",
            "GET http://localhost/ HTTP/1.1\r\n\r\n",
        ] {
            assert!(ask(relay, request).1.starts_with("HTTP/1.1 403"), "{request}");
        }
        // IPv6 is what this is there to avoid.
        let v6 = ask(relay, "CONNECT ::1:443 HTTP/1.1\r\n\r\n").1;
        assert!(v6.starts_with("HTTP/1.1 502"), "{v6}");
    }
}
