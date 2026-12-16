// Exercise the fixture startup and authorization with the TV's Node 0.12.2 as well.
"use strict";
var assert = require("assert");
var fs = require("fs");
var vm = require("vm");
var app = "com.github.depius.uxphotos.mediatest";
var helper = app + ".storage";
var peer = app + ".db8peer";
var source = fs.readFileSync(require("path").join(__dirname, "../platform/webos/b7-native-storage.js"), "utf8");

function fixture(name, call) {
    var method;
    function Service(actual) {
        assert.strictEqual(actual, name);
        this.register = function (verb, handler) {
            assert.strictEqual(verb, "qualify");
            method = handler;
        };
        this.call = function (uri, body, done) { done({payload: call(uri, body)}); };
    }
    vm.runInNewContext(source, {
        setTimeout: setTimeout,
        clearTimeout: clearTimeout,
        require: function (id) {
            if (id === "./package.json") return {name: name};
            if (id === "./protected-db8") return require("../platform/webos/protected-db8");
            if (id === "webos-service") return Service;
            throw new Error(id);
        }
    });
    return function (origin, payload) {
        var result;
        method({
            sender: app,
            ls2Message: origin === null ? null : {senderServiceName: function () { return origin; }},
            payload: payload,
            respond: function (value) { result = value; }
        });
        return result;
    };
}

var record, revision = 0;
var storage = fixture(helper, function (uri, body) {
    if (/\/putKind$/.test(uri)) {
        assert.strictEqual(body.owner, helper);
        assert.strictEqual(body.id, helper + ":1");
    } else if (/\/find$/.test(uri)) {
        return {returnValue: true, results: record ? [record] : []};
    } else {
        assert(/\/put$/.test(uri));
        record = body.objects[0];
        record._id = "test1";
        record._rev = ++revision;
        return {returnValue: true, results: [{id: record._id, rev: record._rev}]};
    }
    return {returnValue: true};
});
assert.strictEqual(storage(null, {appId: app}).status, "sender-api-unavailable");
assert.strictEqual(storage(peer, {appId: app}).status, "caller-denied");
assert.strictEqual(revision, 0);
assert.strictEqual(storage(app, {}).status, "synthetic-trust-verified");
assert.strictEqual(record.value, null);
assert.strictEqual(revision, 2);

var outsider = fixture(peer, function (uri, body) {
    if (uri === "luna://" + helper + "/qualify") {
        assert.strictEqual(body.appId, app);
        return storage(peer, body);
    }
    assert.strictEqual(body.query.from, app + ".ls2probe:1");
    return {returnValue: false, errorCode: -3963};
});
assert.strictEqual(outsider(app, {test: "direct"}).status, "foreign-access-denied-or-filtered");
assert.strictEqual(outsider(app, {test: "helper"}).status, "claimed-app-id-denied");
console.log("Synthetic native DB8 isolation and helper sender checks passed on " + process.version);
