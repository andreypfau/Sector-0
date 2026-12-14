//! The QA harness opens a short-lived connection for most individual requests.
//! Reuse a bounded number of workers, including while a frame is stalled.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const WORKERS: usize = 2;
const PENDING: usize = 8;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LINE_BYTES: u64 = 1024 * 1024;

fn workers<T: Send + 'static>(
    handle: impl Fn(T) + Send + Sync + 'static,
) -> io::Result<mpsc::SyncSender<T>> {
    let (send, receive) = mpsc::sync_channel(PENDING);
    let queue = Arc::new(Mutex::new(receive));
    let handle = Arc::new(handle);
    for id in 0..WORKERS {
        let input = queue.clone();
        let process = handle.clone();
        thread::Builder::new()
            .name(format!("qa-io-{id}"))
            .spawn(move || {
                loop {
                    let msg = {
                        let Ok(receiver) = input.lock() else { break };
                        receiver.recv()
                    };
                    let Ok(msg) = msg else { break };
                    process(msg);
                }
            })?;
    }
    Ok(send)
}

fn serve(stream: TcpStream, reply: &impl Fn(&str) -> String) -> io::Result<()> {
    stream.set_read_timeout(Some(SOCKET_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_TIMEOUT))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(MAX_LINE_BYTES + 1)
            .read_line(&mut line)?;
        if n == 0 || n as u64 > MAX_LINE_BYTES {
            return Ok(());
        }
        let request = line.trim();
        if !request.is_empty() {
            writeln!(reader.get_mut(), "{}", reply(request))?;
        }
    }
}

pub(super) fn listen(
    port: u16,
    reply: impl Fn(&str) -> String + Send + Sync + 'static,
) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let send = workers(move |socket| {
        let _ = serve(socket, &reply);
    })?;
    thread::Builder::new()
        .name("qa-listen".to_owned())
        .spawn(move || {
            for socket in listener.incoming() {
                match socket {
                    Ok(socket) => {
                        // Refuse excess work rather than accumulating threads or
                        // blocking the game while a previous command is pending.
                        if let Err(mpsc::TrySendError::Disconnected(_)) = send.try_send(socket) {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    #[test]
    fn one_connection_can_send_multiple_commands_and_blank_lines() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (worker, _) = listener.accept().unwrap();
        let t = thread::spawn(move || serve(worker, &|s| format!("ok {s}")));
        let mut reader = BufReader::new(socket);
        reader
            .get_mut()
            .write_all(b"  \nfirst\nsecond\r\n")
            .unwrap();
        reader
            .get_mut()
            .shutdown(std::net::Shutdown::Write)
            .unwrap();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "ok first\nok second\n");
        t.join().unwrap().unwrap();
    }

    #[test]
    fn short_requests_reuse_a_bounded_set_of_workers() {
        let (report, done) = mpsc::channel();
        let send = workers(move |i: usize| {
            report.send((i, thread::current().id())).unwrap();
        })
        .unwrap();
        let mut threads = HashSet::new();
        for n in 0..48 {
            send.send(n).unwrap();
            let (idx, id) = done.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(idx, n);
            threads.insert(id);
        }
        assert!(threads.len() <= WORKERS);
        drop(send);
        assert!(matches!(
            done.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn a_full_queue_refuses_excess_callers_then_recovers() {
        let (tx, rx) = mpsc::channel();
        let send = workers(move |wait: mpsc::Receiver<()>| {
            tx.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_secs(3));
        })
        .unwrap();
        let mut hold = Vec::new();
        for _ in 0..WORKERS {
            let (open, gate) = mpsc::channel();
            hold.push(open);
            send.try_send(gate).unwrap();
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        for _ in 0..PENDING {
            send.try_send(mpsc::channel().1).unwrap();
        }
        let status = send.try_send(mpsc::channel().1);
        drop(hold);
        assert!(matches!(status, Err(mpsc::TrySendError::Full(_))));
        for _ in 0..PENDING {
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        send.try_send(mpsc::channel().1).unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
    }
}
