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
