//! Kill test: a writer process is killed (SIGKILL) at random moments while it
//! writes. After every kill the file must open, pass the storage integrity
//! check, contain every write the process reported as committed, and hold fact
//! tables that equal a fresh replay of the operation log.
//!
//! This covers a crashed or killed process. It does not simulate power loss,
//! where the operating system itself loses unwritten data.

use keptdb_core::Store;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

const ROUNDS: u64 = 40;

#[test]
fn survives_being_killed_mid_write() {
    let path = std::env::temp_dir().join(format!("keptdb-kill-{}.db", std::process::id()));
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    let mut seed = 0x9E3779B97F4A7C15u64;
    let mut total_acked = 0;

    for round in 0..ROUNDS {
        let mut child = Command::new(env!("CARGO_BIN_EXE_keptdb"))
            .arg(&path)
            .arg("stress")
            .stdout(Stdio::piped())
            .spawn()
            .expect("start writer");
        let stdout = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            BufReader::new(stdout).lines().map_while(Result::ok).filter_map(|l| l.parse::<i64>().ok()).max()
        });

        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        std::thread::sleep(Duration::from_millis(20 + (seed >> 33) % 180));
        child.kill().expect("kill writer");
        child.wait().unwrap();
        let acked = reader.join().unwrap().unwrap_or(0);

        let mut store = Store::open(&path).expect("file opens after a kill");
        assert!(store.check().unwrap(), "round {round}: storage integrity check failed");
        assert!(store.verify_content().unwrap(), "round {round}: stored content is damaged");
        for item in store.items().unwrap() {
            for v in store.item_history(&item).unwrap() {
                store.read_version(&item, v.number).expect("every version reads back");
            }
        }
        let last = store.last_seq().unwrap();
        assert!(last >= acked, "round {round}: write {acked} was reported committed but the log ends at {last}");
        assert!(last >= total_acked, "round {round}: earlier writes were lost");
        total_acked = acked.max(total_acked);

        let before = store.all_facts().unwrap();
        let conflicts = store.conflicts().unwrap();
        store.rebuild().unwrap();
        assert_eq!(before, store.all_facts().unwrap(), "round {round}: fact tables differ from the log");
        assert_eq!(conflicts, store.conflicts().unwrap(), "round {round}");
    }
    assert!(total_acked > 0, "the writer never committed anything; the test proved nothing");
    eprintln!("kill test: {ROUNDS} kills, {total_acked} writes confirmed, no loss or corruption");
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
}
