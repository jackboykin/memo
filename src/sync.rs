use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

use crate::{Fallible, file, open};

/// How soon a change here is sent on.
const TICK: Duration = Duration::from_secs(1);
/// How often peers swap when nothing changed here, and how long one that did
/// not answer is left alone.
const REST: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(5);
/// Far past what a month of notes comes to.
const MOST: u32 = 64 << 20;

/// Swaps stores with each peer, whichever of the two reaches the other. Only
/// peers are answered: the network must vouch for their addresses.
pub(crate) fn serve(here: SocketAddr, peers: &[SocketAddr]) -> Fallible<()> {
    let listener = TcpListener::bind(here)?;
    let known: Vec<IpAddr> = peers.iter().map(SocketAddr::ip).collect();
    thread::scope(|s| {
        for peer in peers {
            s.spawn(move || follow(peer));
        }
        for stream in listener.incoming() {
            let answered = stream.map_err(Into::into).and_then(|mut stream| {
                if !known.contains(&stream.peer_addr()?.ip()) {
                    return Err("a stranger called".into());
                }
                limit(&stream)?;
                let theirs = receive(&mut stream)?;
                let mut store = open()?.0;
                store.merge(&theirs)?;
                send(&mut stream, &store.bytes()?)
            });
            if let Err(e) = answered {
                eprintln!("memo: answering: {e}");
            }
        }
    });
    Ok(())
}

/// Swaps with one peer whenever the store here changes, and now and then in
/// case it changed there while the two were apart.
fn follow(peer: &SocketAddr) {
    let mut sent = None;
    let mut last: Option<Instant> = None;
    let mut away = false;
    loop {
        let rested = last.is_none_or(|t| t.elapsed() >= REST);
        // Read before the store is, so a change during the swap is sent next.
        let changed = changed();
        if rested || (!away && changed != sent) {
            // A peer that is asleep is no news.
            away = swap(peer).is_err();
            sent = changed;
            last = Some(Instant::now());
        }
        thread::sleep(TICK);
    }
}

fn changed() -> Option<SystemTime> {
    fs::metadata(file().ok()?).ok()?.modified().ok()
}

fn swap(peer: &SocketAddr) -> Fallible<()> {
    let mut stream = TcpStream::connect_timeout(peer, PATIENCE)?;
    limit(&stream)?;
    // Closed before the wait for an answer.
    let ours = open()?.0.bytes()?;
    send(&mut stream, &ours)?;
    let theirs = receive(&mut stream)?;
    Ok(open()?.0.merge(&theirs)?)
}

fn limit(stream: &TcpStream) -> Fallible<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    Ok(stream.set_write_timeout(Some(PATIENCE))?)
}

fn send(stream: &mut TcpStream, bytes: &[u8]) -> Fallible<()> {
    stream.write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
    Ok(stream.write_all(bytes)?)
}

fn receive(stream: &mut TcpStream) -> Fallible<Vec<u8>> {
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size);
    if size > MOST {
        return Err("more than a store can be".into());
    }
    let mut bytes = Vec::new();
    stream.take(size.into()).read_to_end(&mut bytes)?;
    if bytes.len() != size as usize {
        return Err("cut short".into());
    }
    Ok(bytes)
}
