#[test]
fn fill_replaces_named_values_and_keeps_unknown_braces() {
    assert_eq!(
        super::format("x {name} y {other} {name}", &[("name", &7)]),
        "x 7 y {other} 7"
    );
    let value = 7;
    let filled = super::fill("net", "cidr.host_bits", &[("name", &value)]);
    assert_eq!(filled, super::text("net", "cidr.host_bits"));
    assert_eq!(
        super::net::CIDR_HOST_BITS,
        super::text("net", "cidr.host_bits")
    );
}

#[test]
fn the_entry_table_is_sorted_and_unique() {
    assert!(
        super::ENTRIES
            .windows(2)
            .all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1))
    );
}

#[test]
fn every_catalog_file_is_embedded() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../share/bn/catalog");
    let mut on_disk: Vec<String> = std::fs::read_dir(directory)
        .expect("catalog directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "txt"))
        .filter_map(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .collect();
    on_disk.sort();
    let embedded: Vec<&str> = super::FILES.iter().map(|(domain, _)| *domain).collect();
    assert_eq!(embedded, on_disk);
}

#[test]
fn a_key_is_found_only_in_its_domain() {
    const TABLE: &[(&str, &str, &str)] = &[
        ("abi", "name", "one"),
        ("web", "limit", "2"),
        ("web", "name", "three"),
    ];
    assert_eq!(super::find(TABLE, "abi", "name"), Some("one"));
    assert_eq!(super::find(TABLE, "web", "name"), Some("three"));
    assert_eq!(super::find(TABLE, "abi", "limit"), None);
    assert_eq!(super::find(TABLE, "zip", "name"), None);
    assert_eq!(super::find(&[], "web", "name"), None);
}
