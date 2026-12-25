//! This machine's clipboard, shared with the host while the session may
//! control it: what is copied here (text, a picture) goes there and the
//! other way ([`fernsicht_clipboard`]). What this desktop holds when the session
//! starts goes too: the clipboard of the machine the user sits at wins.

use std::net::UdpSocket;

use fernsicht_clipboard::{Clipboard, Content, Current, Place, Sync};
use fernsicht_files::pictures::Pictures;
use fernsicht_proto::{ClipboardAck, ClipboardChunk, MAX_DATAGRAM, Packet};
use fernsicht_secure::session::Transport;

use crate::files::FileLink;
use crate::network::send_packet;

/// Pieces not acknowledged go again after this long.
const RESEND_US: u64 = 300_000;

pub(crate) struct SessionClipboard {
    clipboard: Clipboard,
    sync: Sync,
    pictures: Option<Pictures>,
}

/// The clipboard of `place`, where there is one.
pub(crate) fn open(place: &Place, link: Option<FileLink>) -> Option<SessionClipboard> {
    let opened = match place {
        Place::Off => return None,
        Place::Here => Clipboard::of_session(Current::Report),
        Place::At(socket) => Clipboard::at(socket, Current::Report),
    };
    match opened {
        Ok(clipboard) => {
            log::info!("clipboard shared with the host");
            Some(SessionClipboard {
                clipboard,
                sync: Sync::default(),
                // The picture goes the other way: no limit but the pace.
                pictures: link.and_then(|l| {
                    let id = l.session_id;
                    Pictures::start(id, move |p: &[u8]| l.send(p), || f64::INFINITY)
                        .map_err(|e| log::warn!("clipboard pictures: {e}"))
                        .ok()
                }),
            })
        }
        Err(e) => {
            log::info!("no clipboard: {e}");
            None
        }
    }
}

impl SessionClipboard {
    /// What was copied here goes to the host; pieces not acknowledged go
    /// again.
    pub(crate) fn tick(
        &mut self,
        socket: &UdpSocket,
        crypto: Option<(&Transport, u32)>,
        session_id: u32,
        now_us: u64,
    ) {
        while let Ok(content) = self.clipboard.changes().try_recv() {
            match (content, &mut self.pictures) {
                (Content::Text(text), pictures) => {
                    if self.sync.copied(text)
                        && let Some(p) = pictures
                    {
                        p.outdated();
                    }
                }
                (Content::Picture(png), Some(p)) => {
                    p.copied(png);
                }
                (Content::Picture(_), None) => {}
            }
        }
        if let Some(png) = self.pictures.as_mut().and_then(Pictures::arrived) {
            self.clipboard.set(Content::Picture(png));
        }
        let mut buf = [0u8; MAX_DATAGRAM];
        for (serial, total, offset, data) in self.sync.due(now_us, RESEND_US) {
            let n = ClipboardChunk {
                session_id,
                serial,
                total,
                offset,
            }
            .encode(data, &mut buf);
            send_packet(socket, crypto, &buf[..n]);
        }
    }

    /// A piece of the host's text: acknowledged, and once whole, set here.
    pub(crate) fn piece(
        &mut self,
        socket: &UdpSocket,
        crypto: Option<(&Transport, u32)>,
        c: &ClipboardChunk,
        data: &[u8],
    ) {
        let reply = self.sync.piece(c.serial, c.total, c.offset, data);
        if let Some((serial, upto)) = reply.ack {
            let mut buf = [0u8; ClipboardAck::LEN];
            let n = ClipboardAck {
                session_id: c.session_id,
                serial,
                upto,
            }
            .encode(&mut buf);
            send_packet(socket, crypto, &buf[..n]);
        }
        if let Some(text) = reply.text {
            self.clipboard.set(Content::Text(text));
        }
    }

    /// Takes a packet about a picture; `false`: it is about a file.
    pub(crate) fn on_picture(&self, packet: &Packet<'_>, recv_us: u64) -> bool {
        self.pictures
            .as_ref()
            .is_some_and(|p| p.on_packet(packet, recv_us))
    }

    pub(crate) fn acked(&mut self, a: &ClipboardAck) {
        self.sync.acked(a.serial, a.upto);
    }
}
