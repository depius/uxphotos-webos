"use strict";

var fs = require("fs");
var path = require("path");
var spawn = require("child_process").spawn;
var authority = require("./protected-db8");
var backing = require("./db8-backing");
var application = "com.github.depius.uxphotos";
var serviceName = require("./package.json").name;
var fixture = serviceName === application + ".mediatest.storage";
if (!fixture && serviceName !== application + ".storage") throw new Error("Unexpected storage identity");
var appName = fixture ? application + ".mediatest" : application;
var relay = path.resolve(__dirname, "../../applications", appName, "uxphotos-storage-relay");
var Service = require("webos-service");
var service = new Service(serviceName);
var child;
var relayStage = "not-started";
var relayError = null;
var db8Stage = "not-dispatched";
var trustProbeRunning = false;
var syntheticTrust = "synthetic-storage-relay-trust";

function errorCode(value) {
    return typeof value === "number" || (typeof value === "string" && /^[A-Z0-9_]{1,32}$/.test(value))
        ? value : null;
}

function relayDiagnostics() {
    var status;
    var cwd;
    try { status = fs.statSync(relay).isFile() ? "regular" : "not-regular"; }
    catch (error) { status = errorCode(error.code) || "unknown"; }
    try { cwd = process.cwd(); }
    catch (error) { cwd = errorCode(error.code) || "unknown"; }
    return {path: relay, visibility: status, cwd: cwd, error: relayError};
}

var dispatch = authority(function (slot) {
    if (fixture) return true;
    var protection = backing.protection(fs);
    return protection === "protected" || (slot === "trust" && protection === "integrity-only");
}, function (uri, body, send) {
    var method = uri.slice(uri.lastIndexOf("/") + 1);
    if (fixture) db8Stage = method + " pending";
    var timer = setTimeout(function () { finish(null); }, 1400);
    function finish(result) {
        if (timer === null) return;
        clearTimeout(timer);
        timer = null;
        if (fixture) {
            db8Stage = method + " " + (result && result.returnValue === true ? "ok" :
                result && typeof result.errorCode === "number" ? result.errorCode : "missing-response");
        }
        send(result);
    }
    try {
        service.call(uri, body, function (reply) { finish(reply && reply.payload); });
    } catch (error) {
        finish(null);
    }
}, appName);

// Exercise the fixture's DB8 ownership even when the native trust gate blocks the relay.
// The public fixture route takes no record input and returns only stage results.
function syntheticTrustProbe(message) {
    if (trustProbeRunning) return message.respond({returnValue: false, stage: "busy"});
    trustProbeRunning = true;
    function done(ok, stage) {
        trustProbeRunning = false;
        message.respond({returnValue: ok, stage: stage, db8Stage: db8Stage});
    }
    dispatch(appName, {op: "read", slot: "trust"}, function (before) {
        if (!before.ok || (before.value !== null && before.value !== syntheticTrust)) return done(false, "inspect");
        dispatch(appName, {op: "replace", slot: "trust", expected: before.revision, value: syntheticTrust}, function (written) {
            if (!written.ok) return done(false, "write-and-readback");
            dispatch(appName, {op: "replace", slot: "trust", expected: written.revision, value: null}, function (removed) {
                if (!removed.ok) return done(false, "delete-and-readback");
                done(true, "synthetic-trust-written-read-back-and-deleted");
            });
        });
    });
}

service.register("wake", function (message) {
    if (fixture && message.payload && message.payload.probe === "backing") {
        return message.respond({returnValue: true, protection: backing.protection(fs),
            access: backing.access(fs), relayStage: relayStage, relay: relayDiagnostics(), db8Stage: db8Stage});
    }
    if (fixture && message.payload && message.payload.probe === "synthetic-trust") {
        return syntheticTrustProbe(message);
    }
    if (!child) {
        relayStage = "starting";
        relayError = null;
        var bridge;
        var spawnFailed = function (error) {
            relayStage = "spawn-failed";
            if (fixture) {
                relayError = {code: errorCode(error.code), errno: errorCode(error.errno)};
            }
            if (child === bridge) child = null;
        };
        try {
            bridge = spawn(relay, [], {stdio: ["pipe", "pipe", fixture ? "pipe" : "ignore"]});
        } catch (error) {
            spawnFailed(error);
            return message.respond({returnValue: false});
        }
        child = bridge;
        var pending = "";
        var stopped = function () { if (child === bridge) child = null; };
        bridge.on("error", spawnFailed);
        bridge.on("exit", stopped);
        if (fixture) {
            bridge.stderr.setEncoding("utf8");
            bridge.stderr.on("data", function (output) {
                var stages = output.trim().split("\n");
                var last = stages[stages.length - 1];
                if (/^[a-z-]{1,60}$/.test(last)) relayStage = last;
            });
        }
        bridge.stdin.on("error", function () { bridge.kill(); });
        bridge.stdout.setEncoding("utf8");
        bridge.stdout.on("data", function (chunk) {
            pending += chunk;
            if (Buffer.byteLength(pending, "utf8") > 256 * 1024) return bridge.kill();
            var end = pending.indexOf("\n");
            if (end < 0) return;
            if (end !== pending.length - 1) return bridge.kill();
            var request;
            try { request = JSON.parse(pending); } catch (error) { bridge.kill(); return; }
            pending = "";
            function send(value) { bridge.stdin.write(JSON.stringify(value) + "\n"); }
            if (request && request.op === "probe") {
                return send({ok: true, stage: backing.protection(fs), fixture: fixture});
            }
            if (fixture && (trustProbeRunning || !request || request.slot !== "trust" ||
                (request.op === "replace" && request.value !== null &&
                 request.value !== syntheticTrust))) {
                return send({ok: false, error: "permission"});
            }
            dispatch(appName, request, send);
        });
    }
    message.respond({returnValue: true});
});
