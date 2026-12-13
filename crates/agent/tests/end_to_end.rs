//! Pair a client with an agent and run jobs over a real TLS connection.

use mc_agent::Agent;
use mc_protocol::{Message, RunRequest, Stream};
use mc_security::Identity;
use mc_transport::session::Session;
use mc_transport::{read_message, write_message};
use std::sync::Arc;

async fn start_agent() -> (Arc<Agent>, std::net::SocketAddr, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let id = Identity::load_or_create(dir.path()).unwrap();
    let agent = Arc::new(
        Agent::new(
            id,
            mc_core::local_machine("worker"),
            dir.path().to_path_buf(),
            Box::new(|_| {}),
        )
        .unwrap(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(agent.clone().serve(listener));
    (agent, addr, dir)
}

fn run(program: &str, args: &[&str]) -> Message {
    Message::Run(RunRequest {
        job_id: uuid::Uuid::new_v4(),
        program: program.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: None,
        workspace: None,
        env: vec![("MC_TEST".into(), "yes".into())],
    })
}

/// Collect stdout and the exit code of one job.
async fn collect(s: &mut Session) -> (String, Option<i32>, Vec<String>) {
    let (mut out, mut errors) = (String::new(), vec![]);
    loop {
        match read_message(&mut s.stream).await.unwrap().unwrap() {
            Message::Output {
                stream: Stream::Stdout,
                data,
                ..
            } => out.push_str(&data),
            Message::Output { .. } => {}
            Message::Error { message, .. } => errors.push(message),
            Message::Exit { code, .. } => return (out, code, errors),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test]
async fn unpaired_clients_cannot_run_jobs_and_paired_ones_can() {
    let (agent, addr, _d) = start_agent().await;
    let cdir = tempfile::tempdir().unwrap();
    let cid = Identity::load_or_create(cdir.path()).unwrap();
    let me = mc_core::local_machine("laptop");

    // Not paired yet: refused.
    let mut s = Session::open(&cid, &me, &[addr]).await.unwrap();
    assert_eq!(s.server.name, "worker");
    write_message(&mut s.stream, &run("echo", &["hi"]))
        .await
        .unwrap();
    match read_message(&mut s.stream).await.unwrap().unwrap() {
        Message::Error { message, .. } => assert!(message.contains("not paired")),
        other => panic!("expected refusal, got {other:?}"),
    }

    // Wrong code, then the right one.
    let bad = mc_security::pairing_proof("000000", &cid.fingerprint, &s.server_fp);
    write_message(&mut s.stream, &Message::Pair { proof: bad })
        .await
        .unwrap();
    assert!(matches!(
        read_message(&mut s.stream).await.unwrap(),
        Some(Message::Error { .. })
    ));
    let good = mc_security::pairing_proof(&agent.pairing_code(), &cid.fingerprint, &s.server_fp);
    write_message(&mut s.stream, &Message::Pair { proof: good })
        .await
        .unwrap();
    assert_eq!(
        read_message(&mut s.stream).await.unwrap(),
        Some(Message::Paired)
    );

    // Now jobs run, with env passed through and exit codes returned.
    write_message(&mut s.stream, &run("sh", &["-c", "echo $MC_TEST; exit 7"]))
        .await
        .unwrap();
    let (out, code, _) = collect(&mut s).await;
    assert_eq!(out, "yes\n");
    assert_eq!(code, Some(7));

    // Trust survives a reconnect.
    let mut s2 = Session::open(&cid, &me, &[addr]).await.unwrap();
    write_message(&mut s2.stream, &run("echo", &["again"]))
        .await
        .unwrap();
    assert_eq!(collect(&mut s2).await.0, "again\n");
}

#[tokio::test]
async fn a_cancelled_job_stops() {
    let (agent, addr, _d) = start_agent().await;
    let cdir = tempfile::tempdir().unwrap();
    let cid = Identity::load_or_create(cdir.path()).unwrap();
    let mut s = Session::open(&cid, &mc_core::local_machine("laptop"), &[addr])
        .await
        .unwrap();
    let proof = mc_security::pairing_proof(&agent.pairing_code(), &cid.fingerprint, &s.server_fp);
    write_message(&mut s.stream, &Message::Pair { proof })
        .await
        .unwrap();
    read_message(&mut s.stream).await.unwrap();

    let msg = run("sh", &["-c", "sleep 30; echo never"]);
    let Message::Run(RunRequest { job_id, .. }) = &msg else {
        unreachable!()
    };
    let job_id = *job_id;
    write_message(&mut s.stream, &msg).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    write_message(&mut s.stream, &Message::Cancel { job_id })
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let (out, code, _) = collect(&mut s).await;
    assert!(started.elapsed().as_secs() < 5, "job did not stop promptly");
    assert_eq!(out, "");
    assert_eq!(code, None, "killed by a signal, so no exit code");
}
