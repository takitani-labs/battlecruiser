use super::*;

#[tokio::test]
async fn a_client_gets_what_the_daemon_said_before_it_ended() {
    let folder = tempfile::tempdir().unwrap();
    // Which part of a connection gets its turn first is random.
    for _ in 0..50 {
        let (hub, mut heard) = mpsc::channel(8);
        let terminals = Terminals::new(
            vec![],
            hub.clone(),
            [folder.path().into(), "battlecruiserd".into()],
            tokio::sync::watch::channel(Default::default()).1,
            Arc::new(crate::pictures::Pictures::new(
                folder.path().join("pictures"),
            )),
        );
        let terminals = Arc::new(terminals);
        let (mut window, stream) = Stream::pair().unwrap();
        let build = String::new();
        let hello = bc_proto::encode(&ClientMsg::Hello {
            proto: PROTO,
            build,
        });
        window.write_all(&hello).await.unwrap();
        let connection = tokio::spawn(async move { client(stream, 1, hub, &terminals).await });
        let (_, peer) = heard.recv().await.unwrap().peer.unwrap();
        let Peer::Window { tx, cancel, .. } = peer else {
            panic!()
        };
        tx.send(Arc::new(b"an answer".to_vec())).unwrap();
        drop(cancel);
        let mut said = String::new();
        window.read_to_string(&mut said).await.unwrap();
        assert_eq!(said, "an answer");
        connection.await.unwrap().unwrap();
    }
}
