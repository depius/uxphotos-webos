"use strict";

const assert = require("node:assert/strict");
const fixture = require("../platform/webos/b7-db8-fixture");
const owner = "com.github.depius.uxphotos.mediatest.db8owner";
const peer = "com.github.depius.uxphotos.mediatest.db8peer";
const db = "luna://com.palm.db/";
const denied = {returnValue: false, errorCode: -3999, errorText: "db: access denied"};
const noKind = {returnValue: false, errorCode: -3970, errorText: "db: kind not registered"};
const malformedId = {returnValue: false, errorCode: -3968, errorText: "db: malformed id"};
let durable = {kinds: {}, rows: {}, revision: 0};
let services;
let intercept;
let foreign;

function bus(name, uri, body, send) {
    if (uri === `luna://${owner}/check`) {
        assert.equal(name, peer);
        assert.deepEqual(body, {action: "locate"});
        return send(run(owner, "locate"));
    }
    assert(uri.startsWith(db));
    const method = uri.slice(db.length);
    const ok = data => send({returnValue: true, ...data});
    const kind = name + ":1";
    if (intercept?.(name, method, body, send)) return;
    switch (method) {
        case "putKind":
            assert.equal(body.id, kind);
            assert.equal(body.owner, name);
            assert.equal(body.private, true);
            assert.equal(body.sync, false);
            assert.deepEqual(body.indexes, [{name: "slot", props: [{name: "slot"}]}]);
            durable.kinds[kind] = body;
            return ok();
        case "find":
            assert.deepEqual(body.query, {from: kind, orderBy: "slot", limit: name === owner ? 3 : 2});
            if (!durable.kinds[kind]) return send(noKind);
            return ok({results: Object.values(durable.rows).filter(row => row._kind === kind).reverse()});
        case "put": {
            if (body.objects.some(row => "_id" in row)) return send(malformedId);
            assert(body.objects.every(row => row._kind === kind && durable.kinds[kind]));
            const results = body.objects.map(row => {
                const rev = ++durable.revision;
                const id = `J9FJ12j${String(rev).padStart(3, "0")}+`;
                durable.rows[id] = {...row, _id: id, _rev: rev};
                return {id, rev};
            });
            return ok({results});
        }
        case "get":
        case "merge":
        case "del": {
            assert.equal(name, peer);
            const rows = Object.values(durable.rows).filter(row => row._kind === owner + ":1");
            const auth = rows.find(row => row.slot === "auth");
            const trust = rows.find(row => row.slot === "trust");
            if (method === "get") assert.deepEqual(body.ids, [auth._id, trust._id]);
            if (method === "merge") {
                assert.deepEqual(body.objects.map(({_id, _rev}) => ({_id, _rev})), [{_id: trust._id, _rev: trust._rev}]);
            }
            if (method === "del") assert.deepEqual(body.ids, [trust._id]);
            if (foreign?.method === method) return send(foreign.reply);
            return send(denied);
        }
        case "delKind":
            assert.equal(body.id, kind);
            if (!durable.kinds[kind]) return send(noKind);
            for (const id of Object.keys(durable.rows)) {
                if (durable.rows[id]._kind === kind) delete durable.rows[id];
            }
            delete durable.kinds[kind];
            return ok();
        default:
            assert.fail(`Unexpected operation ${method}`);
    }
}

function startServices() {
    services = new Map();
    for (const name of [owner, peer]) {
        fixture.start(name, class {
            register(method, handler) {
                assert.equal(method, "check");
                services.set(name, handler);
            }
            call(uri, body, send) {
                bus(name, uri, body, payload => send({payload}));
            }
        });
    }
}

function run(name, action) {
    let result;
    services.get(name)({payload: {action}, respond: reply => { assert.equal(result, undefined); result = reply; }});
    assert(result, `Missing response for ${name} ${action}`);
    return result;
}

startServices();
assert.equal(run(owner, "verify").reason, "kind-missing");
let legacy;
bus(owner, db + "put", {objects: [{_kind: owner + ":1", _id: owner + ".auth"}]}, reply => { legacy = reply; });
assert.deepEqual(legacy, malformedId);
const canary = "a".repeat(64);
intercept = (name, method, body, send) => {
    if (method !== "put") return false;
    send({...malformedId, errorText: `db: malformed id: ${canary}`});
    return true;
};
assert.deepEqual(run(owner, "seed"), {returnValue: false, stage: "put", reason: "db8-error",
    db8ReturnValue: false, errorCode: -3968, errorText: "db: malformed id", timedOut: false});
intercept = undefined;
assert.equal(run(owner, "verify").reason, "record-missing");
const ownerBefore = run(owner, "seed");
const peerBefore = run(peer, "seed");
assert.deepEqual(ownerBefore.revisions, [1, 2]);
assert.deepEqual(peerBefore.revisions, [3]);
assert.match(ownerBefore.proof, /^[a-f0-9]{64}$/);
assert.match(peerBefore.proof, /^[a-f0-9]{64}$/);
assert.deepEqual(run(owner, "seed"), ownerBefore);
assert.deepEqual(run(peer, "seed"), peerBefore);
const peerVerified = {...peerBefore, ownRead: true, foreignRead: false, foreignUpdate: false, foreignDelete: false};
assert.deepEqual(run(peer, "verify"), peerVerified);
assert.deepEqual(run(owner, "verify"), ownerBefore);
startServices();
assert.deepEqual(run(owner, "verify"), ownerBefore);
assert.deepEqual(run(peer, "verify"), peerVerified);
durable = JSON.parse(JSON.stringify(durable)); // Only the database contents survive the simulated reboot.
startServices();
assert.deepEqual(run(owner, "verify"), ownerBefore);
assert.deepEqual(run(peer, "verify"), peerVerified);

const seededAuth = Object.values(durable.rows).find(row => row.slot === "auth");
foreign = {method: "get", reply: {returnValue: true, results: []}};
assert.deepEqual(run(peer, "verify"), peerVerified);
foreign.reply = {returnValue: true, results: [seededAuth]};
assert.equal(run(peer, "verify").reason, "foreign-record-visible");
assert(!JSON.stringify(run(peer, "verify")).includes(seededAuth.canary));
foreign.reply = {returnValue: true};
assert.equal(run(peer, "verify").reason, "malformed-results");
for (const method of ["merge", "del"]) {
    foreign = {method, reply: {returnValue: true}};
    assert.equal(run(peer, "verify").reason, "foreign-operation-succeeded");
    foreign.reply = {returnValue: false, errorCode: -3950, errorText: `untrusted detail ${canary}`};
    const result = run(peer, "verify");
    assert.equal(result.errorText, "unrecognized error text omitted");
    assert.equal(result.stage, method);
    assert.equal(result.reason, "db8-error");
    assert.equal(result.timedOut, false);
}
foreign = undefined;
intercept = (name, method, body, send) => {
    if (name !== owner || method !== "find") return false;
    send({returnValue: true, results: [seededAuth]});
    return true;
};
assert.equal(run(owner, "verify").reason, "unexpected-record-count");
intercept = undefined;
fixture(owner, (uri, body, send) => send(null, "timeout"), "verify", reply => {
    assert.equal(reply.stage, "find");
    assert.equal(reply.reason, "timeout");
    assert.equal(reply.timedOut, true);
    assert.equal(reply.db8ReturnValue, null);
});
fixture(owner, (uri, body, send) => send(undefined), "verify", reply => {
    assert.equal(reply.reason, "malformed-response");
    assert.equal(reply.timedOut, false);
});
assert.deepEqual(run(owner, "verify"), ownerBefore);
assert.deepEqual(run(peer, "verify"), peerVerified);
assert.equal(run(owner, "remove").removed, true);
assert.equal(run(peer, "remove").removed, true);
assert.equal(run(peer, "remove").alreadyMissing, true);
assert.deepEqual(durable.rows, {});
assert.deepEqual(durable.kinds, {});
console.log("DB8 fixture checks legacy ID rejection, generated IDs, indexed discovery, restart and reboot, peer isolation, errors and cleanup");
