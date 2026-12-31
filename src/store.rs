// Mail and event obligations share one SQL transaction. A committed event is
// replayable by its stable ID even if we stop between publish and indexing.
use super::*;
use dostoevsky_core::node::{Context, Message, Node, Partition, config_from_json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};
use tokio::sync::{oneshot, watch};
pub type Feed = Arc<Node>;
type Work = Box<dyn FnOnce(&Connection, &Feed) -> Result<V> + Send>;
struct Job {
    run: Work,
    answer: oneshot::Sender<Result<V>>,
    bytes: usize,
}
pub struct Store {
    write: mpsc::SyncSender<Job>,
    read: Vec<mpsc::SyncSender<Job>>,
    rr: AtomicUsize,
    wake: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
    pub dir: std::path::PathBuf,
    pub origin: String,
}
const BUSY: Error = Error(503, "store busy");
fn connection(file: &policy::MailboxFile, read: bool) -> Result<Connection> {
    let c = if read {
        Connection::open_with_flags(
            file.path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?
    } else {
        file.open()?
    };
    c.busy_timeout(Duration::from_secs(5))?;
    c.execute_batch("PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;")?;
    if read {
        c.execute_batch("PRAGMA query_only=ON;")?
    }
    Ok(c)
}
impl Store {
    pub fn open(
        file: &policy::MailboxFile,
        origin: String,
    ) -> std::result::Result<Db, Box<dyn std::error::Error>> {
        let dir = file.path().parent().unwrap().to_owned();
        let config =
            config_from_json(br#"{"Node":"inbox","Nodes":["inbox"],"Topics":{"mailbox":1}}"#)
                .map_err(|e| format!("{e:?}"))?;
        let feed = Node::open(&dir.join("mail-events.dost"), &config)
            .map_err(|e| format!("Dostoevsky: {e:?}"))?;
        let mut read = vec![];
        for lane in 0..5 {
            let (tx, rx) = mpsc::sync_channel::<Job>(if lane == 4 { 1 } else { 64 });
            read.push(tx);
            let mut c = connection(file, true).map_err(|_| "open reader")?;
            let n = feed.clone();
            thread::spawn(move || {
                for job in rx {
                    if job.answer.is_closed() {
                        continue;
                    }
                    let answer = (|| {
                        let t = c.transaction()?;
                        let result = (job.run)(&t, &n)?;
                        t.commit()?;
                        Ok(result)
                    })();
                    let _ = job.answer.send(answer);
                }
            });
        }
        let (write, rx) = mpsc::sync_channel::<Job>(128);
        let wake = Arc::new(Mutex::new(HashMap::<String, watch::Sender<u64>>::new()));
        let db = Arc::new(Self {
            write,
            read,
            rr: AtomicUsize::new(0),
            wake: wake.clone(),
            dir,
            origin,
        });
        let (trigger, flush) = mpsc::sync_channel(1);
        let index = connection(file, true).map_err(|_| "open projection")?;
        let nf = feed.clone();
        let primary = Arc::downgrade(&db);
        thread::spawn(move || {
            loop {
                if primary.strong_count() == 0 {
                    break;
                }
                match project(&index, &nf, &primary) {
                    Ok(true) => continue,
                    Err(e) => {
                        eprintln!("projection deferred {e:?}");
                        thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                    _ => {}
                }
                if flush.recv().is_err() {
                    break;
                }
            }
        });
        let mut c = connection(file, false).map_err(|_| "open writer")?;
        thread::spawn(move || {
            let mut pending = None;
            while let Some(first) = pending.take().or_else(|| rx.recv().ok()) {
                let mut size = first.bytes;
                let mut jobs = vec![first];
                while jobs.len() < 32 {
                    let Ok(j) = rx.try_recv() else { break };
                    if size + j.bytes > 1024 * 1024 {
                        pending = Some(j);
                        break;
                    }
                    size += j.bytes;
                    jobs.push(j)
                }
                let mut results = vec![];
                let commit = (|| -> Result<(Vec<String>, bool)> {
                    let mut tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    let revision = |c: &Connection| {
                        c.query_row("SELECT revision FROM center_state", [], |r| {
                            r.get::<_, i64>(0)
                        })
                    };
                    let rev = revision(&tx)?;
                    let before: i64 =
                        tx.query_row("SELECT coalesce(max(seq),0) FROM projection", [], |r| {
                            r.get(0)
                        })?;
                    for job in jobs {
                        let point = tx.savepoint()?;
                        let res = (job.run)(&point, &feed);
                        if res.is_ok() {
                            point.commit()?
                        } else {
                            point.finish()?
                        }
                        results.push((job.answer, res));
                    }
                    let changed = tx
                        .prepare("SELECT seat FROM projection WHERE seq>?1 UNION SELECT m.sender FROM projection p JOIN messages m ON m.id=p.mid WHERE p.seq>?1")?
                        .query_map([before], |r| r.get(0))?
                        .collect::<rusqlite::Result<Vec<String>>>()?;
                    let global = revision(&tx)? != rev;
                    tx.commit()?;
                    Ok((changed, global))
                })();
                if let Ok((changed, global)) = &commit
                    && (*global || !changed.is_empty())
                {
                    if !changed.is_empty() {
                        let _ = trigger.try_send(());
                    }
                    let mut map = wake.lock().unwrap();
                    map.retain(|_, v| v.receiver_count() > 0);
                    for key in changed
                        .iter()
                        .flat_map(|k| [k.clone(), format!("desk:{k}")])
                        .chain(["*".to_string()])
                    {
                        if let Some(s) = map.get(&key) {
                            s.send_modify(|v| *v = v.wrapping_add(1));
                        }
                    }
                }
                for (answer, res) in results {
                    let _ = answer.send(if commit.is_ok() { res } else { Err(BUSY) });
                }
            }
        });
        Ok(db)
    }
    pub fn subscribe(&self, key: String) -> watch::Receiver<u64> {
        let mut map = self.wake.lock().unwrap();
        map.entry(key)
            .or_insert_with(|| watch::channel(0).0)
            .subscribe()
    }
    pub async fn run(
        &self,
        write: bool,
        bytes: usize,
        f: impl FnOnce(&Connection, &Feed) -> Result<V> + Send + 'static,
    ) -> Result<V> {
        self.dispatch(write, bytes, false, f).await
    }
    pub async fn dispatch(
        &self,
        write: bool,
        bytes: usize,
        event_read: bool,
        f: impl FnOnce(&Connection, &Feed) -> Result<V> + Send + 'static,
    ) -> Result<V> {
        const STALLED: Error = Error(503, "event log stalled, retain cursor");
        if event_read && watchdog::stalled() {
            return Err(STALLED);
        }
        let (answer, rx) = oneshot::channel();
        let chan = if event_read {
            &self.read[4]
        } else if write {
            &self.write
        } else {
            &self.read[self.rr.fetch_add(1, Ordering::Relaxed) % 4]
        };
        chan.try_send(Job {
            run: Box::new(f),
            answer,
            bytes,
        })
        .map_err(|_| BUSY)?;
        if event_read {
            return tokio::time::timeout(Duration::from_millis(watchdog::DEADLINE), rx)
                .await
                .map_err(|_| STALLED)?
                .map_err(|_| BUSY)?;
        }
        rx.await.map_err(|_| BUSY)?
    }
}
fn publish(p: &V, feed: &Feed, ctx: &Context) -> Result<(i64, String)> {
    let id = field(&p, "event")?.to_string();
    let key = field(&p, "seat")?.to_string();
    let bytes = p.to_string().into_bytes();
    let rec = match feed
        .read_by_id(&ctx, &Partition::new("mailbox", 0), &id)
        .map_err(|_| BUSY)?
    {
        Some(r) => r,
        None => feed
            .publish(
                &ctx,
                "mailbox",
                Message {
                    id: id.clone(),
                    key: key.clone(),
                    value: Some(bytes.clone()),
                },
            )
            .map_err(|_| BUSY)?,
    };
    if rec.key != key || rec.value.get() != Some(bytes.as_slice()) {
        return Err(CONFLICT);
    }
    Ok((rec.offset, id))
}
// One outstanding acknowledgement job at most. Never keep a SQLite cursor
// open while publishing or waiting for the primary transaction to commit.
fn project(c: &Connection, feed: &Feed, primary: &std::sync::Weak<Store>) -> Result<bool> {
    let pending = rows(
        c,
        "SELECT seq,event,seat,mid,kind FROM projection p WHERE offset IS NULL AND NOT EXISTS(SELECT 1 FROM projection_fences f WHERE f.seat=p.seat) ORDER BY seq LIMIT 64",
        [],
    )?;
    if pending.is_empty() {
        return Ok(false);
    }
    let batch = watchdog::PROJECT.enter();
    #[cfg(feature = "isolated-fixtures")]
    if std::env::var_os("INBOX_TEST_STALL_ONCE").is_some() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| thread::sleep(Duration::from_millis(6500)));
    }
    let ctx = Context::background();
    let mut done = vec![];
    let mut failed = HashMap::new();
    for row in pending {
        let seat = field(&row, "seat")?.to_owned();
        if failed.contains_key(&seat) {
            continue;
        }
        if watchdog::stalled() {
            break;
        }
        match publish(&row, feed, &ctx) {
            Ok(ack) => done.push(ack),
            Err(error) => {
                let seq = row["seq"].as_i64().ok_or(BAD)?;
                eprintln!("projection fenced at seq {seq} for {seat:?}: {error:?}");
                failed.insert(
                    seat,
                    (
                        seq,
                        if error.0 == 409 {
                            "event conflict"
                        } else {
                            "publish or validation failed"
                        },
                    ),
                );
            }
        }
    }
    let slow = watchdog::stalled();
    drop(batch);
    if slow {
        thread::sleep(Duration::from_millis(250));
    }
    if failed.is_empty() && done.is_empty() {
        return Ok(true);
    }
    let (answer, rx) = oneshot::channel();
    let job = Job {
        answer,
        bytes: 0,
        run: Box::new(move |tx, _| {
            for (offset, id) in done {
                tx.execute(
                    "UPDATE projection SET offset=? WHERE event=? AND offset IS NULL",
                    params![offset, id],
                )?;
            }
            for (seat, (seq, reason)) in failed {
                tx.execute(
                    "INSERT OR IGNORE INTO projection_fences VALUES(?,?,?,?)",
                    params![seat, seq, reason, now()],
                )?;
            }
            Ok(V::Null)
        }),
    };
    primary
        .upgrade()
        .ok_or(BUSY)?
        .write
        .send(job)
        .map_err(|_| BUSY)?;
    rx.blocking_recv().map_err(|_| BUSY)??;
    Ok(true)
}
pub fn events(c: &Connection, feed: &Feed, seat: &str, after: i64) -> Result<V> {
    if watchdog::stalled() {
        return Err(Error(503, "event log stalled, retain cursor"));
    }
    let _read = watchdog::READ.enter();
    let pairs = rows(
        c,
        "SELECT seq,event,offset FROM projection WHERE seat=? AND seq>? ORDER BY seq LIMIT 100",
        params![seat, after],
    )?;
    let fence = rows(
        c,
        "SELECT seq,reason,since FROM projection_fences WHERE seat=?",
        [seat],
    )?
    .pop();
    let mut events = vec![];
    let mut cursor = after;
    for pair in pairs {
        let Some(off) = pair["offset"].as_i64() else {
            break;
        };
        let record = feed
            .read(
                &Context::background(),
                &Partition::new("mailbox", 0),
                off,
                false,
            )
            .map_err(|_| BUSY)?;
        if record.key != seat || pair["event"] != record.id {
            return Err(BUSY);
        }
        let data: V = serde_json::from_slice(record.value.get().ok_or(BUSY)?).map_err(|_| BUSY)?;
        if data["seq"] != pair["seq"] || data["seat"] != seat {
            return Err(BUSY);
        }
        cursor = pair["seq"].as_i64().ok_or(BUSY)?;
        events.push(data);
    }
    let mut page = json!({"events":events,"cursor":cursor,"source":"dostoevsky","projector":watchdog::health()});
    if let Some(f) = fence {
        page["fence"] = f
    }
    Ok(page)
}
