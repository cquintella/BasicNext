// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The C exports without a policy argument store the default cookie policy,
//! as the interpreter does.

use super::*;

#[test]
fn cookie_jar_set_stores_the_default_policy() {
    let jar = bn_web_cookie_jar_create();
    let status = bn_web_cookie_jar_set(
        jar,
        c_string("sid"),
        c_string("1"),
        c_string("example.com"),
        c_string("/"),
        60_000,
    );
    assert_eq!(status, BN_WEB_OK);
    let stored = table()
        .lock_table()
        .cookie_jars
        .get(&jar)
        .and_then(|stored| stored.options("sid", "example.com", "/"));
    assert_eq!(stored, Some(CookieOptions::default()));
}
