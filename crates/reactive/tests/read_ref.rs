use floem_reactive::{
    LocalReadRef, LocalWriteRef, ReadRef, RwSignal, SignalRead, SignalWrite, SyncReadRef,
    SyncStorage, SyncWriteRef, UnsyncStorage, WriteRef,
};

#[test]
fn read_ref_derefs_to_inner_value() {
    let signal = RwSignal::new(vec![10, 20, 30]);

    let read = signal.read();
    assert_eq!(read.len(), 3);
    assert_eq!(read[0], 10);
    assert_eq!(read[2], 30);
}

#[test]
fn read_untracked_also_derefs() {
    let signal = RwSignal::new(String::from("hello"));

    let read = signal.read_untracked();
    assert_eq!(read.as_str(), "hello");
}

#[test]
fn an_app_can_name_what_a_signal_gives_back() {
    fn local(signal: &RwSignal<i32, UnsyncStorage>) -> LocalReadRef<'_, i32> {
        match signal.read() {
            ReadRef::Local(value) => value,
            ReadRef::Sync(_) => panic!("a signal of one thread"),
        }
    }
    fn local_mut(signal: &RwSignal<i32, UnsyncStorage>) -> LocalWriteRef<'_, i32> {
        match signal.write() {
            WriteRef::Local(value) => value,
            WriteRef::Sync(_) => panic!("a signal of one thread"),
        }
    }
    fn sync(signal: &RwSignal<i32, SyncStorage>) -> SyncReadRef<'_, i32> {
        match signal.read() {
            ReadRef::Sync(value) => value,
            ReadRef::Local(_) => panic!("a signal any thread can use"),
        }
    }
    fn sync_mut(signal: &RwSignal<i32, SyncStorage>) -> SyncWriteRef<'_, i32> {
        match signal.write() {
            WriteRef::Sync(value) => value,
            WriteRef::Local(_) => panic!("a signal any thread can use"),
        }
    }

    let signal = RwSignal::new(1);
    assert_eq!(*local(&signal), 1);
    *WriteRef::Local(local_mut(&signal)) = 2;
    assert_eq!(*local(&signal), 2);

    let signal = RwSignal::new_sync(1);
    assert_eq!(*sync(&signal), 1);
    *WriteRef::Sync(sync_mut(&signal)) = 2;
    assert_eq!(*sync(&signal), 2);
}
