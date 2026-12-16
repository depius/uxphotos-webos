/* Only packaged in the synthetic Media Test storage build. */
"use strict";

var app = "com.github.depius.uxphotos.mediatest";
var helper = app + ".storage";
var peer = app + ".db8peer";
var name = require("./package.json").name;
if (name !== helper && name !== peer) throw new Error("Unexpected native storage fixture identity");
var service = new (require("webos-service"))(name);
var db = "luna://com.palm.db/";
var query = {from: app + ".ls2probe:1", where: [{prop: "slot", op: "=", val: "trust"}]};
var busy = false;

function call(uri, body, done) {
    var timer = setTimeout(function () { finish(null); }, 1400);
    function finish(payload) {
        if (timer === null) return;
        clearTimeout(timer);
        timer = null;
        done(payload);
    }
    try { service.call(uri, body, function (reply) { finish(reply && reply.payload); }); }
    catch (error) { finish(null); }
}

function sender(message) {
    var raw = message.ls2Message;
    if (!raw || typeof raw.senderServiceName !== "function") return null;
    try { return raw.senderServiceName() || ""; }
    catch (error) { return null; }
}

var authority = name === helper && require("./protected-db8")(function (slot) {
    return slot === "trust";
}, call, app);

function qualifyTrust(caller, done) {
    var created = "native-ls2-helper-created";
    var updated = "native-ls2-helper-updated";
    authority(caller, {op: "read", slot: "trust"}, function (before) {
        if (!before.ok) return done(false, "helper-db8-read");
        if (before.value !== null && before.value !== created && before.value !== updated) {
            return done(false, "unexpected-fixture-value");
        }
        authority(caller, {op: "replace", slot: "trust", expected: before.revision,
            value: before.value === created ? updated : created}, function (written) {
            if (!written.ok) return done(false, "helper-db8-write-readback");
            authority(caller, {op: "replace", slot: "trust", expected: written.revision,
                value: null}, function (removed) {
                done(removed.ok, removed.ok ? "synthetic-trust-verified" : "helper-db8-delete-readback");
            });
        });
    });
}

function denied(reply) {
    return reply && reply.returnValue === false && (reply.errorCode === -3963 || reply.errorCode === -3999);
}

function qualifyPeerRead(done) {
    call(db + "find", {query: query}, function (read) {
        if (!denied(read) && !(read && read.returnValue === true &&
            Array.isArray(read.results) && read.results.length === 0 && !read.next)) {
            return done(false, "foreign-read-unverified");
        }
        call(db + "merge", {query: query, props: {value: "native-ls2-peer-canary"}}, function (write) {
            if (!denied(write) && !(write && write.returnValue === true && write.count === 0)) {
                return done(false, "foreign-update-unverified");
            }
            call(db + "del", {query: query}, function (removed) {
                var ruledOut = !!denied(removed) || !!(removed && removed.returnValue === true && removed.count === 0);
                done(ruledOut, ruledOut ? "foreign-access-denied-or-filtered" : "foreign-delete-unverified");
            });
        });
    });
}

service.register("qualify", function (message) {
    var caller = sender(message);
    if (caller === null) return message.respond({returnValue: false, status: "sender-api-unavailable"});
    if (caller !== app) return message.respond({returnValue: false, status: "caller-denied"});
    if (busy) return message.respond({returnValue: false, status: "busy"});
    busy = true;
    function done(ok, status) {
        busy = false;
        message.respond({returnValue: ok, status: status});
    }
    if (name === helper) return qualifyTrust(caller, done);
    if (message.payload && message.payload.test === "direct") return qualifyPeerRead(done);
    if (message.payload && message.payload.test === "helper") {
        // The helper must use the actual peer sender even when the JSON claims the app's ID.
        return call("luna://" + helper + "/qualify", {appId: app}, function (reply) {
            var refused = !!(reply && reply.returnValue === false && reply.status === "caller-denied");
            done(refused, refused ? "claimed-app-id-denied" : "helper-denial-unverified");
        });
    }
    done(false, "invalid-fixture-action");
});
