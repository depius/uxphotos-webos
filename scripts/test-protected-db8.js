"use strict";

const assert = require("node:assert/strict");
const authority = require("../platform/webos/protected-db8");
const app = "com.github.depius.uxphotos";
const kind = app + ".storage:1";
let database = {records: {}, revision: 0};
let protectedStorage = true;
let fault;
let requests = 0;

function db(uri, body, send) {
    requests++;
    switch (uri) {
        case "luna://com.palm.db/putKind":
            assert.deepEqual(body, {id: kind, owner: app + ".storage", private: true, sync: false,
                indexes: [{name: "slot", props: [{name: "slot"}]}]});
            return send({returnValue: true});
        case "luna://com.palm.db/find": {
            assert.equal(body.query.from, kind);
            assert.equal(body.query.limit, 2);
            const [{prop, op, val}] = body.query.where;
            assert.equal(prop, "slot");
            assert.equal(op, "=");
            if (fault === "offline") return send(null);
            if (fault === "denied") return send({returnValue: false, errorCode: -3963, errorText: "synthetic private data"});
            const selected = database.records[val];
            return send({returnValue: true, results: selected ? [selected] : []});
        }
        case "luna://com.palm.db/put": {
            assert.equal(body.objects.length, 1);
            const [object] = body.objects;
            const current = database.records[object.slot];
            const id = current ? current._id : "++JZk1sXY" + (database.revision + 1);
            if (current) {
                assert.equal(object._id, current._id);
                assert.equal(object._rev, current._rev);
            } else {
                assert(!("_id" in object));
                assert(!("_rev" in object));
            }
            const rev = ++database.revision;
            database.records[object.slot] = {...object, _id: id, _rev: rev};
            if (fault === "bad-readback") database.records[object.slot].value = "different synthetic value";
            return send({returnValue: true, results: [{id, rev}]});
        }
        default:
            assert.fail(`Unexpected operation ${uri}`);
    }
}

function run(store, request) {
    let result;
    store(request, reply => { assert.equal(result, undefined); result = reply; });
    assert(result);
    return result;
}

function store(caller = app) {
    const request = authority(() => protectedStorage, db);
    return (body, done) => request(caller, body, done);
}

const read = slot => ({op: "read", slot});
const replace = (slot, expected, value) => ({op: "replace", slot, expected, value});
const writeLogin = replace("login", null, "synthetic-session-only");
const pins = "synthetic-origin-and-fingerprint";
const fixture = app + ".mediatest";
const fixtureDispatch = authority(() => true, (uri, body, send) => {
    assert.equal(uri, "luna://com.palm.db/putKind");
    assert.equal(body.owner, fixture + ".storage");
    assert.equal(body.id, fixture + ".storage:1");
    send(null);
}, fixture);
assert.deepEqual(run(fixtureDispatch.bind(null, app), read("trust")), {ok: false, error: "permission"});
assert.deepEqual(run(fixtureDispatch.bind(null, fixture), read("trust")), {ok: false, error: "unavailable"});
assert.deepEqual(run(store(app + ".unrelated"), writeLogin), {ok: false, error: "permission"});
protectedStorage = false;
assert.deepEqual(run(store(), writeLogin), {ok: false, error: "unavailable"});
assert.equal(requests, 0);
protectedStorage = true;
assert.deepEqual(run(store(), read("login")), {ok: true, revision: null, value: null});
assert.deepEqual(run(store(), writeLogin), {ok: true, revision: 1});
assert.deepEqual(run(store(), replace("trust", null, pins)), {ok: true, revision: 2});
database = JSON.parse(JSON.stringify(database));
assert.deepEqual(run(store(), read("trust")), {ok: true, revision: 2, value: pins});
assert.deepEqual(run(store(), read("login")), {ok: true, revision: 1, value: "synthetic-session-only"});
assert.deepEqual(run(store(), replace("login", 1, null)), {ok: true, revision: 3});
assert.deepEqual(run(store(), replace("login", 1, "stale-synthetic-session")), {ok: false, error: "conflict"});
assert.deepEqual(run(store(), writeLogin), {ok: false, error: "conflict"});
assert.deepEqual(run(store(), read("login")), {ok: true, revision: 3, value: null});
assert.deepEqual(run(store(app + ".mediatest.db8peer"), replace("trust", 2, "bad")), {ok: false, error: "permission"});
assert.deepEqual(run(store(), read("trust")), {ok: true, revision: 2, value: pins});
assert.deepEqual(run(store(), read("__proto__")), {ok: false, error: "invalid"});
fault = "offline";
assert.deepEqual(run(store(), read("trust")), {ok: false, error: "unavailable"});
fault = "denied";
assert.deepEqual(run(store(), read("trust")), {ok: false, error: "permission"});
fault = "bad-readback";
assert.deepEqual(run(store(), replace("login", 3, "synthetic-new-login")), {ok: false, error: "conflict"});
fault = undefined;
database.records.trust._kind = "different:1";
assert.deepEqual(run(store(), read("trust")), {ok: false, error: "invalid"});

let inFlight;
const busy = authority(() => true, (uri, body, reply) => { inFlight = reply; }).bind(null, app);
let first;
busy(read("login"), result => { first = result; });
assert.deepEqual(run(busy, writeLogin), {ok: false, error: "conflict"});
inFlight(null);
assert.deepEqual(first, {ok: false, error: "unavailable"});
console.log("Protected DB8 record tests passed for isolation, readback, restart, sign-out tombstones and stale writes");
