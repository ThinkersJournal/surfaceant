// SPDX-License-Identifier: MIT OR Apache-2.0

//! README: `Config` is `Clone`, so a program can keep one and hand a copy to `run`.

use surfaceant_client::Config;

#[test]
fn config_is_clone_and_the_copy_equals_the_original_field_by_field() {
    let c = Config {
        relay: "wss://relay.example".into(),
        channel_id: "c".into(),
        token: "t".into(),
        target: "http://127.0.0.1:1".into(),
    };
    let d = c.clone();
    assert_eq!(
        (&d.relay, &d.channel_id, &d.token, &d.target),
        (&c.relay, &c.channel_id, &c.token, &c.target)
    );
}
