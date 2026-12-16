// Run with Node 0.12.2 as well as current Node. The old parser is part of this test.
"use strict";

var assert = require("assert");
var EventEmitter = require("events").EventEmitter;
var fs = require("fs");
var path = require("path");
var vm = require("vm");
var file = path.join(__dirname, "../platform/webos/storage-service.js");
var source = fs.readFileSync(file, "utf8");
var fixture = "com.github.depius.uxphotos.mediatest.storage";
var production = "com.github.depius.uxphotos.storage";

function start(name, immediateFailure) {
    var method;
    var spawns = 0;
    var row;
    var revision = 0;
    var bridge = new EventEmitter();
    bridge.stdin = new EventEmitter();
    bridge.stdout = new EventEmitter();
    bridge.stderr = new EventEmitter();
    bridge.stdout.setEncoding = bridge.stderr.setEncoding = function () {};
    function Service(actual) {
        assert.strictEqual(actual, name);
        this.register = function (verb, handler) {
            assert.strictEqual(verb, "wake");
            method = handler;
        };
        this.call = function (uri, body, read) {
            assert.strictEqual(name, fixture, "Production wake must not call DB8");
            var result = {returnValue: true};
            if (uri === "luna://com.palm.db/putKind") {
                assert.strictEqual(body.id, fixture + ":1");
                assert.strictEqual(body.owner, fixture);
            } else if (uri === "luna://com.palm.db/find") {
                assert.strictEqual(body.query.where[0].val, "trust");
                result.results = row ? [row] : [];
            } else {
                assert.strictEqual(uri, "luna://com.palm.db/put");
                var record = body.objects[0];
                assert.strictEqual(record._kind, fixture + ":1");
                assert.strictEqual(record.slot, "trust");
                assert.strictEqual(record.value, revision === 0 ? "synthetic-storage-relay-trust" : null);
                if (row) assert.strictEqual(record._rev, row._rev);
                record._id = "test1";
                record._rev = ++revision;
                row = record;
                result.results = [{id: record._id, rev: record._rev}];
            }
            read({payload: result});
        };
    }
    vm.runInNewContext(source, {
        __dirname: "/usr/palm/services/" + name,
        process: {cwd: function () { return "/"; }},
        setTimeout: setTimeout,
        clearTimeout: clearTimeout,
        require: function (id) {
            if (id === "./package.json") return {name: name};
            if (id === "webos-service") return Service;
            if (id === "fs") return {statSync: function (target) {
                assert.strictEqual(target, path.resolve("/usr/palm/applications/com.github.depius.uxphotos.mediatest/uxphotos-storage-relay"));
                var error = new Error("unavailable");
                error.code = "ENOENT";
                throw error;
            }};
            if (id === "./protected-db8") return require("../platform/webos/protected-db8");
            if (id === "./db8-backing") return {
                protection: function () { return "fixture-protection"; },
                access: function () { return {uid: 6064}; },
            };
            if (id === "child_process") return {spawn: function () {
                spawns++;
                if (immediateFailure) {
                    var error = new Error("ignored");
                    error.code = "EINVAL";
                    error.errno = -22;
                    throw error;
                }
                return bridge;
            }};
            return require(id);
        },
    }, file);
    assert.strictEqual(typeof method, "function");
    return {
        wake: function (payload) {
            var reply;
            method({payload: payload, respond: function (value) { reply = value; }});
            return reply;
        },
        spawns: function () { return spawns; },
        record: function () { return row; },
        spawnError: function () {
            var error = new Error("this detail should not appear in the reply");
            error.code = "ENOENT";
            error.errno = -2;
            bridge.emit("error", error);
        },
    };
}

var helper = start(fixture);
var metadata = helper.wake({probe: "backing"});
assert.strictEqual(metadata.returnValue, true);
assert.strictEqual(metadata.access.uid, 6064);
assert.strictEqual(helper.spawns(), 0);
var synthetic = helper.wake({probe: "synthetic-trust", slot: "login", value: "ignored"});
assert.strictEqual(synthetic.returnValue, true);
assert.strictEqual(synthetic.stage, "synthetic-trust-written-read-back-and-deleted");
assert.strictEqual(helper.record().value, null);
assert.strictEqual(helper.record()._rev, 2);
assert.strictEqual(helper.spawns(), 0);
assert.strictEqual(helper.wake({}).returnValue, true);
assert.strictEqual(helper.spawns(), 1);
helper.spawnError();
metadata = helper.wake({probe: "backing"});
assert.strictEqual(metadata.relayStage, "spawn-failed");
assert.strictEqual(metadata.relay.path, path.resolve("/usr/palm/applications/com.github.depius.uxphotos.mediatest/uxphotos-storage-relay"));
assert.strictEqual(metadata.relay.visibility, "ENOENT");
assert.strictEqual(metadata.relay.cwd, "/");
assert.strictEqual(JSON.stringify(metadata.relay.error), '{"code":"ENOENT","errno":-2}');
assert.strictEqual(helper.wake({}).returnValue, true);
assert.strictEqual(helper.wake({probe: "backing"}).relay.error, null);

var failed = start(fixture, true);
assert.strictEqual(failed.wake({}).returnValue, false);
assert.strictEqual(JSON.stringify(failed.wake({probe: "backing"}).relay.error), '{"code":"EINVAL","errno":-22}');

var ordinary = start(production);
var response = ordinary.wake({probe: "synthetic-trust"});
assert.strictEqual(JSON.stringify(response), '{"returnValue":true}');
assert.strictEqual(ordinary.spawns(), 1);
ordinary.spawnError();
assert.strictEqual(JSON.stringify(ordinary.wake({probe: "backing"})), '{"returnValue":true}');
console.log("Storage service cold registration, wake and fixture-only authority passed on " + process.version);
