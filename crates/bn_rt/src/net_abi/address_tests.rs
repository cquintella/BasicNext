use super::{
    ADDRESS_LISTS, AddressesHandle, HeldAddresses, bn_rt_net_addresses_free,
    bn_rt_net_addresses_retain,
};

/// The last holder frees the list; a free past the last finds nothing
/// (it was a double free on a raw pointer before the generation table).
#[test]
fn the_last_holder_frees_the_list_once() {
    let id = ADDRESS_LISTS
        .lock()
        .expect("lists")
        .insert(
            HeldAddresses {
                list: AddressesHandle::from_addresses(Vec::new()),
                holders: 1,
            },
            usize::MAX,
        )
        .expect("insert");
    let handle = id as *mut std::ffi::c_void;
    assert_eq!(bn_rt_net_addresses_retain(handle), 0);
    bn_rt_net_addresses_free(handle);
    assert!(
        ADDRESS_LISTS.lock().expect("lists").get(id).is_some(),
        "one holder left"
    );
    bn_rt_net_addresses_free(handle);
    assert!(ADDRESS_LISTS.lock().expect("lists").get(id).is_none());
    bn_rt_net_addresses_free(handle);
}

/// The program that lists the neighbors leads a process group, as one that
/// `HOST.Exec` starts does; a plain start would leave it in the group of the test.
#[cfg(unix)]
#[test]
fn neighbor_fd_isolation_the_program_starts_as_one_of_host_exec() {
    let printed = super::system_program("/bin/sh", &["-c", "echo $$; ps -o pgid= -p $$"])
        .expect("the program ran");
    let ids: Vec<&str> = printed.split_whitespace().collect();
    assert!(
        matches!(ids[..], [process, group] if process == group),
        "{printed}"
    );
}
