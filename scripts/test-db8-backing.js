"use strict";

const assert = require("node:assert/strict");
const {protection} = require("../platform/webos/db8-backing");

function probe({legacy = false, dirMode = 0o755, fileMode = 0o644, symlink = false,
                service = "com.palm.db", uid = 0, extra = [], unavailable} = {}) {
    const config = "/etc/palm/db8/maindb.conf";
    const file = name => [config, "/var/db/main/LOCK", "/var/db/main/MANIFEST-000002"].includes(name);
    return protection({
        readdirSync(name) {
            return name === "/proc" ? ["1", "self"] : ["LOCK", "MANIFEST-000002", ...extra];
        },
        lstatSync(name) {
            if (unavailable && name === "/var/db/main") throw Object.assign(new Error(), {code: unavailable});
            const regular = file(name);
            return {
                uid: 0,
                mode: name === "/var/db/main" || legacy && name === "/var/db" ? dirMode : regular && name !== config ? fileMode : 0o755,
                isDirectory: () => !regular,
                isFile: () => regular && !(symlink && name.endsWith("LOCK")),
                size: 512,
            };
        },
        readFileSync(name) {
            if (name.endsWith("/status")) return `Uid: ${uid} ${uid} ${uid} ${uid}\n`;
            if (name.endsWith("/cmdline")) return legacy
                ? "/usr/bin/mojodb-luna\0/var/db\0/var/db\0"
                : `/usr/sbin/mojodb-luna\0-c\0${config}\0`;
            assert.equal(name, config, "DB8 payload files must never be read");
            return JSON.stringify({db: {path: "/var/db/main", service_name: service}});
        },
    });
}

assert.equal(probe(), "integrity-only");
assert.equal(probe({dirMode: 0o700}), "integrity-only");
assert.equal(probe({legacy: true, dirMode: 0o700}), "protected");
assert.equal(probe({legacy: true}), "db8-layout-unverified");
assert.equal(probe({fileMode: 0o666}), "db8-unprotected");
assert.equal(probe({symlink: true}), "db8-unprotected");
assert.equal(probe({extra: ["other-store"]}), "db8-layout-unverified");
assert.equal(probe({unavailable: "ENOENT"}), "db8-metadata-inaccessible");
assert.equal(probe({unavailable: "EACCES"}), "db8-metadata-inaccessible");
assert.equal(probe({unavailable: "EIO"}), "db8-metadata-unavailable");
assert.equal(probe({service: "com.webos.mediadb"}), "db8-main-config-unverified");
assert.equal(probe({uid: 5000}), "db8-main-unidentified");
console.log("DB8 integrity and confidentiality gates passed");
