use axum_test::WsMessage;
use myapps_notes::NotesApp;
use yrs::sync::{Message as SyncWrapper, SyncMessage};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, GetString, ReadTxn, StateVector, Text, Transact, Update};

async fn app() -> myapps_test_harness::TestApp {
    myapps_test_harness::spawn_app(vec![Box::new(NotesApp::new())]).await
}

fn encode_step1(sv: StateVector) -> Vec<u8> {
    SyncWrapper::Sync(SyncMessage::SyncStep1(sv)).encode_v1()
}

fn encode_update(update: Vec<u8>) -> Vec<u8> {
    SyncWrapper::Sync(SyncMessage::Update(update)).encode_v1()
}

fn decode(bytes: &[u8]) -> SyncWrapper {
    SyncWrapper::decode_v1(bytes).expect("decode sync message")
}

#[tokio::test]
async fn ws_initial_doc_is_empty_when_no_updates_persisted() {
    let app = app().await;
    app.login_as("test", "pass").await;

    let uuid = "abcdef0123456789abcdef0123456789";
    // Insert a note with legacy markdown body. The server must NOT seed this
    // into the CRDT — Tiptap's collaboration extension expects the field to
    // be a Y.XmlFragment and would crash on a Y.Text seeded by the server.
    sqlx::query(
        "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, 'Seed', 'Hello world')",
    )
    .bind(uuid)
    .execute(&app.pool)
    .await
    .unwrap();

    let mut ws = app
        .server
        .get_websocket(&format!("/notes/{uuid}/ws"))
        .expect_failure()
        .await
        .into_websocket()
        .await;

    // Discard server's initial SyncStep1.
    let _ = ws.receive_bytes().await;

    ws.send_message(WsMessage::Binary(
        encode_step1(StateVector::default()).into(),
    ))
    .await;

    let bytes = ws.receive_bytes().await;
    let SyncWrapper::Sync(SyncMessage::SyncStep2(diff)) = decode(&bytes) else {
        panic!("expected SyncStep2, got {:?}", decode(&bytes));
    };

    // Empty doc → empty diff (no operations to ship).
    assert!(
        diff.is_empty() || diff == vec![0, 0],
        "expected empty diff, got {diff:?}"
    );

    // And the persisted update log is still empty.
    let count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM notes_note_updates WHERE note_id = (SELECT id FROM notes_notes WHERE client_uuid = ?)",
    )
    .bind(uuid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(count.0, 0);
}

#[tokio::test]
async fn ws_two_clients_converge_on_same_note() {
    let app = app().await;
    app.login_as("test", "pass").await;

    let uuid = "11111111111111111111111111111111";
    sqlx::query(
        "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, 'Conv', '')",
    )
    .bind(uuid)
    .execute(&app.pool)
    .await
    .unwrap();

    let mut a = app
        .server
        .get_websocket(&format!("/notes/{uuid}/ws"))
        .expect_failure()
        .await
        .into_websocket()
        .await;
    let _ = a.receive_bytes().await;

    let mut b = app
        .server
        .get_websocket(&format!("/notes/{uuid}/ws"))
        .expect_failure()
        .await
        .into_websocket()
        .await;
    let _ = b.receive_bytes().await;

    // Peer A produces an edit locally, encodes the diff, and pushes it.
    let a_doc = Doc::new();
    let a_text = a_doc.get_or_insert_text("body");
    let update_bytes = {
        let mut txn = a_doc.transact_mut();
        a_text.insert(&mut txn, 0, "from-A");
        txn.encode_update_v1()
    };
    a.send_message(WsMessage::Binary(encode_update(update_bytes).into()))
        .await;

    // Peer B receives the broadcast Update.
    let bytes = b.receive_bytes().await;
    let SyncWrapper::Sync(SyncMessage::Update(received)) = decode(&bytes) else {
        panic!("expected Update on B, got {:?}", decode(&bytes));
    };

    let b_doc = Doc::new();
    let b_text = b_doc.get_or_insert_text("body");
    {
        let mut txn = b_doc.transact_mut();
        txn.apply_update(Update::decode_v1(&received).unwrap())
            .unwrap();
    }
    assert_eq!(b_text.get_string(&b_doc.transact()), "from-A");

    let count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM notes_note_updates WHERE note_id = (SELECT id FROM notes_notes WHERE client_uuid = ?)",
    )
    .bind(uuid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert!(
        count.0 >= 1,
        "expected at least one persisted update, got {}",
        count.0
    );
}

#[tokio::test]
async fn ws_two_clients_converge_on_title() {
    let app = app().await;
    app.login_as("test", "pass").await;

    let uuid = "44444444444444444444444444444444";
    sqlx::query(
        "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, '', '')",
    )
    .bind(uuid)
    .execute(&app.pool)
    .await
    .unwrap();

    let mut a = app
        .server
        .get_websocket(&format!("/notes/{uuid}/ws"))
        .expect_failure()
        .await
        .into_websocket()
        .await;
    let _ = a.receive_bytes().await;

    let mut b = app
        .server
        .get_websocket(&format!("/notes/{uuid}/ws"))
        .expect_failure()
        .await
        .into_websocket()
        .await;
    let _ = b.receive_bytes().await;

    // Peer A mutates the `title` Y.Text and broadcasts the update.
    let a_doc = Doc::new();
    let a_title = a_doc.get_or_insert_text("title");
    let update_bytes = {
        let mut txn = a_doc.transact_mut();
        a_title.insert(&mut txn, 0, "Hello, world");
        txn.encode_update_v1()
    };
    a.send_message(WsMessage::Binary(encode_update(update_bytes).into()))
        .await;

    // Peer B receives the broadcast and applies it to its own doc.
    let bytes = b.receive_bytes().await;
    let SyncWrapper::Sync(SyncMessage::Update(received)) = decode(&bytes) else {
        panic!("expected Update on B, got {:?}", decode(&bytes));
    };
    let b_doc = Doc::new();
    let b_title = b_doc.get_or_insert_text("title");
    {
        let mut txn = b_doc.transact_mut();
        txn.apply_update(Update::decode_v1(&received).unwrap())
            .unwrap();
    }
    assert_eq!(b_title.get_string(&b_doc.transact()), "Hello, world");
}

#[tokio::test]
async fn ws_rejects_unknown_uuid() {
    let app = app().await;
    app.login_as("test", "pass").await;

    let resp = app
        .server
        .get_websocket("/notes/00000000000000000000000000000000/ws")
        .expect_failure()
        .await;
    assert_eq!(resp.status_code(), 403);
}

#[tokio::test]
async fn idle_eviction_compacts_update_log_into_one_snapshot() {
    use myapps_notes::sync;

    let app = app().await;
    app.login_as("test", "pass").await;

    let uuid = "22222222222222222222222222222222";
    let note_id: (i64,) = sqlx::query_as(
        "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, 'Compact', '') RETURNING id",
    )
    .bind(uuid)
    .fetch_one(&app.pool)
    .await
    .unwrap();
    let note_id = note_id.0;

    // Generate three legitimate yrs updates from a fresh client doc and
    // persist them straight to the update log (simulating three WS messages
    // already absorbed by the server).
    let client = Doc::new();
    let text = client.get_or_insert_text("body");
    for chunk in ["alpha ", "beta ", "gamma"] {
        let update = {
            let mut txn = client.transact_mut();
            let end = text.get_string(&txn).len() as u32;
            text.insert(&mut txn, end, chunk);
            txn.encode_update_v1()
        };
        sqlx::query("INSERT INTO notes_note_updates (note_id, update_blob) VALUES (?, ?)")
            .bind(note_id)
            .bind(&update)
            .execute(&app.pool)
            .await
            .unwrap();
    }

    let (before,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM notes_note_updates WHERE note_id = ?")
            .bind(note_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(before, 3, "expected 3 persisted updates before compaction");

    // Materialise the room (rebuilds the doc from the update log), then run
    // eviction with idle_threshold_secs=0 so it qualifies immediately.
    let rooms = sync::new_rooms();
    sync::acquire_room(&rooms, &app.pool, uuid, note_id)
        .await
        .unwrap();
    sync::evict_idle_rooms(&rooms, &app.pool, 0).await;

    let (after,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM notes_note_updates WHERE note_id = ?")
            .bind(note_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(after, 1, "expected 1 row after compaction snapshot");

    // The remaining row encodes the merged state.
    let (blob,): (Vec<u8>,) =
        sqlx::query_as("SELECT update_blob FROM notes_note_updates WHERE note_id = ?")
            .bind(note_id)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    let restored = Doc::new();
    let restored_text = restored.get_or_insert_text("body");
    {
        let mut txn = restored.transact_mut();
        txn.apply_update(Update::decode_v1(&blob).unwrap()).unwrap();
    }
    assert_eq!(
        restored_text.get_string(&restored.transact()),
        "alpha beta gamma"
    );

    // And the room is gone from the registry.
    assert!(rooms.read().await.is_empty());
}

#[tokio::test]
async fn idle_eviction_drops_room_of_deleted_note_and_still_compacts_others() {
    use myapps_notes::sync;

    let app = app().await;
    app.login_as("test", "pass").await;

    let mut ids = Vec::new();
    for uuid in [
        "44444444444444444444444444444444",
        "55555555555555555555555555555555",
    ] {
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, 'N', '') RETURNING id",
        )
        .bind(uuid)
        .fetch_one(&app.pool)
        .await
        .unwrap();
        for _ in 0..2 {
            sqlx::query("INSERT INTO notes_note_updates (note_id, update_blob) VALUES (?, ?)")
                .bind(id)
                .bind(
                    Doc::new()
                        .transact()
                        .encode_state_as_update_v1(&StateVector::default()),
                )
                .execute(&app.pool)
                .await
                .unwrap();
        }
        ids.push((uuid, id));
    }

    let rooms = sync::new_rooms();
    for (uuid, id) in &ids {
        sync::acquire_room(&rooms, &app.pool, uuid, *id)
            .await
            .unwrap();
    }
    // The first note goes away while its room is still in memory: its
    // snapshot INSERT now fails the foreign key.
    sqlx::query("DELETE FROM notes_notes WHERE id = ?")
        .bind(ids[0].1)
        .execute(&app.pool)
        .await
        .unwrap();

    sync::evict_idle_rooms(&rooms, &app.pool, 0).await;

    assert!(rooms.read().await.is_empty(), "both rooms must be evicted");
    let (left,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM notes_note_updates WHERE note_id = ?")
            .bind(ids[1].1)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(left, 1, "the surviving note is still compacted");
}

#[tokio::test]
async fn acquire_room_skips_corrupted_update_rows() {
    use myapps_notes::sync;

    let app = app().await;
    app.login_as("test", "pass").await;

    let uuid = "33333333333333333333333333333333";
    let (note_id,): (i64,) = sqlx::query_as(
        "INSERT INTO notes_notes (user_id, client_uuid, title, body) VALUES (1, ?, 'Corrupt', '') RETURNING id",
    )
    .bind(uuid)
    .fetch_one(&app.pool)
    .await
    .unwrap();

    let client = Doc::new();
    let text = client.get_or_insert_text("body");
    let first = {
        let mut txn = client.transact_mut();
        text.insert(&mut txn, 0, "hello");
        txn.encode_update_v1()
    };
    let second = {
        let mut txn = client.transact_mut();
        let end = text.get_string(&txn).len() as u32;
        text.insert(&mut txn, end, " world");
        txn.encode_update_v1()
    };

    // Sandwich a garbage row between two legitimate updates.
    for blob in [&first[..], &[0xFF, 0xFF, 0xFF, 0xFF][..], &second[..]] {
        sqlx::query("INSERT INTO notes_note_updates (note_id, update_blob) VALUES (?, ?)")
            .bind(note_id)
            .bind(blob)
            .execute(&app.pool)
            .await
            .unwrap();
    }

    // acquire_room must NOT fail — one bad row should never brick a note.
    let rooms = sync::new_rooms();
    let room = sync::acquire_room(&rooms, &app.pool, uuid, note_id)
        .await
        .expect("acquire_room must tolerate a corrupted update row");
    let room_text = room.doc.get_or_insert_text("body");
    assert_eq!(
        room_text.get_string(&room.doc.transact()),
        "hello world",
        "the two valid updates should still replay"
    );
}

#[tokio::test]
async fn ws_rejects_unauthenticated() {
    let app = app().await;
    // No login.
    let resp = app
        .server
        .get_websocket("/notes/00000000000000000000000000000000/ws")
        .expect_failure()
        .await;
    // The auth middleware redirects unauthenticated requests to /login.
    assert_eq!(resp.status_code(), 303);
}
