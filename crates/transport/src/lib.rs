//! Length-delimited framing of protocol messages over a byte stream.
//!
//! Frames are a 4-byte big-endian length followed by a JSON body. Encryption
//! (mutual, TLS 1.3) lives in [`tls`].

pub mod session;
pub mod tls;

use anyhow::{bail, Result};
use mc_protocol::Message;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Upper bound on one frame, to stop a bad peer exhausting memory.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

pub async fn write_message<W: AsyncWrite + Unpin>(w: &mut W, msg: &Message) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    if body.len() > MAX_FRAME {
        bail!("frame too large: {} bytes", body.len());
    }
    w.write_u32(body.len() as u32).await?;
    w.write_all(&body).await?;
    w.flush().await?;
    Ok(())
}

/// Returns `Ok(None)` on a clean end of stream.
pub async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> Result<Option<Message>> {
    let len = match r.read_u32().await {
        Ok(n) => n as usize,
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if len > MAX_FRAME {
        bail!("frame too large: {len} bytes");
    }
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).await?;
    Ok(Some(serde_json::from_slice(&buf)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::Message;

    #[tokio::test]
    async fn tls_reports_both_fingerprints() {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        let server_id = mc_security::Identity::load_or_create(d1.path()).unwrap();
        let client_id = mc_security::Identity::load_or_create(d2.path()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let acc = tls::acceptor(&server_id).unwrap();
        let srv = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let (mut s, fp) = tls::accept(&acc, tcp).await.unwrap();
            let m = read_message(&mut s).await.unwrap().unwrap();
            (fp, m)
        });
        let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (mut c, server_fp) = tls::connect(&tls::connector(&client_id).unwrap(), tcp)
            .await
            .unwrap();
        let msg = Message::Paired;
        write_message(&mut c, &msg).await.unwrap();
        let (client_fp, got) = srv.await.unwrap();
        assert_eq!(server_fp, server_id.fingerprint);
        assert_eq!(client_fp, client_id.fingerprint);
        assert_eq!(got, msg);
    }

    #[tokio::test]
    async fn frames_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let msg = Message::Error {
            job_id: None,
            message: "hi".into(),
        };
        write_message(&mut a, &msg).await.unwrap();
        drop(a);
        assert_eq!(read_message(&mut b).await.unwrap(), Some(msg));
        assert_eq!(read_message(&mut b).await.unwrap(), None);
    }
}
