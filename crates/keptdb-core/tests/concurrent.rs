//! Two connections to one database file writing at the same time, as the
//! server and its background reader do.

use keptdb_core::{Cardinality, Durability, Store};

#[test]
fn two_connections_can_write_at_once() {
    let path = std::env::temp_dir().join(format!("keptdb-concurrent-{}.db", std::process::id()));
    let clean = || {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    };
    clean();
    Store::open_with(&path, Durability::Fast).unwrap().define_attribute("lives_in", Cardinality::One, "").unwrap();

    let writers: Vec<_> = (0..2)
        .map(|w| {
            let path = path.clone();
            std::thread::spawn(move || -> Result<(), String> {
                let mut s = Store::open_with(&path, Durability::Fast).map_err(|e| e.to_string())?;
                for i in 0..300 {
                    if w == 0 {
                        s.put(&format!("person {}", i % 20), "lives_in", &format!("city {i}"), i).map_err(|e| format!("put {i}: {e}"))?;
                    } else {
                        s.store_item(&format!("note {}", i % 20), &format!("text {i}\n\nmore {i}")).map_err(|e| format!("store {i}: {e}"))?;
                    }
                }
                Ok(())
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap().unwrap();
    }
    let s = Store::open_with(&path, Durability::Fast).unwrap();
    assert_eq!(s.last_seq().unwrap(), 600, "every write got its own number");
    assert!(s.check().unwrap());
    assert!(s.verify_content().unwrap());
    drop(s);
    clean();
}
