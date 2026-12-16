/* Engineering fixture. This service can only access generated canaries under the Media Test ID. */
"use strict";

var crypto = require("crypto");
var owner = "com.github.depius.uxphotos.mediatest.db8owner";
var peer = "com.github.depius.uxphotos.mediatest.db8peer";
var db = "luna://com.palm.db/";
var ownerCheck = "luna://" + owner + "/check";
var denied = [-3963, -3999];

function positiveInteger(value) {
    return typeof value === "number" && value > 0 && value <= 9007199254740991 && value === Math.floor(value);
}

function validId(id) {
    return positiveInteger(id) || (typeof id === "string" && /^[A-Za-z0-9+/_=-]{1,128}$/.test(id));
}

function ok(reply) { return reply.returnValue === true; }
function refused(reply) { return reply.returnValue === false && denied.indexOf(reply.errorCode) !== -1; }

function safeText(value) {
    if (typeof value !== "string") return null;
    // DB8 may append input to its error text. Only disclose known static messages.
    var known = /^db: (malformed id|access denied|permission denied|kind not registered|I\/O error|invalid query|no index for query|quota exceeded|revision mismatch|object not found)(?=$|[:\s])/i.exec(value);
    return known ? known[0] : "unrecognized error text omitted";
}

function failure(stage, reason, reply) {
    return {returnValue: false, stage: stage, reason: reason,
        db8ReturnValue: reply && typeof reply.returnValue === "boolean" ? reply.returnValue : null,
        errorCode: reply && typeof reply.errorCode === "number" ? reply.errorCode : null,
        errorText: safeText(reply && reply.errorText), timedOut: reason === "timeout"};
}

function fixture(name, call, action, done) {
    if (name !== owner && name !== peer) return done(failure("action", "unknown-identity"));
    var kind = name + ":1";
    var slots = name === owner ? ["auth", "trust"] : ["control"];

    function request(method, body, validate, next, uri) {
        call(uri || db + method, body, function (reply, transportError) {
            var reason = transportError;
            if (!reason) {
                reason = reply && typeof reply.returnValue === "boolean" ? validate(reply) : "malformed-response";
            }
            if (reason) return done(failure(method, reason, reply));
            next(reply);
        });
    }

    function expectSuccess(reply) {
        if (ok(reply)) return null;
        if (refused(reply)) return "denied";
        return reply.errorCode === -3970 ? "kind-missing" : "db8-error";
    }

    function discover(emptyAllowed, next) {
        request("find", {query: {from: kind, orderBy: "slot", limit: slots.length + 1}}, function (reply) {
            var reason = expectSuccess(reply);
            if (reason) return reason;
            if (!Array.isArray(reply.results)) return "malformed-results";
            if (reply.next) return "unexpected-page";
            if (!reply.results.length) return emptyAllowed ? null : "record-missing";
            if (reply.results.length !== slots.length) return "unexpected-record-count";
            var ids = [];
            for (var i = 0; i < slots.length; i++) {
                var rows = reply.results.filter(function (row) { return row && row.slot === slots[i]; });
                if (rows.length !== 1) return "duplicate-or-missing-slot";
                var row = rows[0];
                if (row._kind !== kind || !validId(row._id) || !positiveInteger(row._rev) ||
                    typeof row.canary !== "string" || !/^[a-f0-9]{64}$/.test(row.canary) || ids.indexOf(row._id) !== -1) {
                    return "invalid-record";
                }
                ids.push(row._id);
            }
            return null;
        }, function (reply) {
            next(reply.results.slice().sort(function (a, b) { return a.slot < b.slot ? -1 : 1; }));
        });
    }

    function snapshot(rows) {
        var hash = crypto.createHash("sha256");
        rows.forEach(function (row) { hash.update(row.canary); });
        return {returnValue: true, proof: hash.digest("hex"), revisions: rows.map(function (row) { return row._rev; })};
    }

    function seed() {
        request("putKind", {id: kind, owner: name, private: true, sync: false,
            indexes: [{name: "slot", props: [{name: "slot"}]}]}, expectSuccess, function () {
            discover(true, function (existing) {
                if (existing.length) return done(snapshot(existing));
                var objects = slots.map(function (slot) {
                    return {_kind: kind, slot: slot, canary: crypto.randomBytes(32).toString("hex")};
                });
                request("put", {objects: objects}, function (reply) {
                    return expectSuccess(reply) || (!validReferences(reply.results, slots.length) ? "invalid-put-results" : null);
                }, function (reply) {
                    discover(false, function (rows) {
                        if (!rows.every(function (row, i) {
                            return row.canary === objects[i].canary && reply.results.some(function (ref) {
                                return ref.id === row._id && ref.rev === row._rev;
                            });
                        })) return done(failure("find", "write-readback-mismatch", {returnValue: true}));
                        done(snapshot(rows));
                    });
                });
            });
        });
    }

    function validReferences(refs, count) {
        return Array.isArray(refs) && refs.length === count && refs.every(function (ref, i) {
            return ref && validId(ref.id) && positiveInteger(ref.rev) && (!i || ref.id !== refs[0].id);
        });
    }

    function expectDenial(reply) {
        if (refused(reply)) return null;
        return ok(reply) ? "foreign-operation-succeeded" : expectSuccess(reply);
    }

    function verifyPeer(rows) {
        // DB8 IDs are synthetic locators. Give the peer exact targets without granting kind access.
        request("owner-locator", {action: "locate"}, function (reply) {
            if (!ok(reply)) return "owner-discovery-failed";
            return validReferences(reply.records, 2) ? null : "invalid-owner-locators";
        }, function (ownerReply) {
            var refs = ownerReply.records;
            var trust = refs[1];
            request("get", {ids: [refs[0].id, trust.id]}, function (reply) {
                if (!ok(reply)) return expectDenial(reply);
                if (!Array.isArray(reply.results)) return "malformed-results";
                return reply.results.length ? "foreign-record-visible" : null;
            }, function () {
                request("merge", {objects: [{_id: trust.id, _rev: trust.rev, canary: new Array(65).join("f")}]}, expectDenial, function () {
                    request("del", {ids: [trust.id]}, expectDenial, function () {
                        var result = snapshot(rows);
                        result.ownRead = true;
                        result.foreignRead = false;
                        result.foreignUpdate = false;
                        result.foreignDelete = false;
                        done(result);
                    });
                });
            });
        }, ownerCheck);
    }

    if (action === "seed") return seed();
    if (action === "remove") return request("delKind", {id: kind}, function (reply) {
        return reply.returnValue === false && reply.errorCode === -3970 ? null : expectSuccess(reply);
    }, function (reply) {
        done({returnValue: true, removed: ok(reply), alreadyMissing: !ok(reply)});
    });
    if (action === "verify") return discover(false, name === peer ? verifyPeer : function (rows) { done(snapshot(rows)); });
    if (name === owner && action === "locate") return discover(false, function (rows) {
        done({returnValue: true, records: rows.map(function (row) { return {id: row._id, rev: row._rev}; })});
    });
    done(failure("action", "unknown-action"));
}

fixture.start = function (name, Service) {
    if (name !== owner && name !== peer) throw new Error("Unrecognized fixture service ID");
    var service = new Service(name);
    var running = false;
    service.register("check", function (message) {
        if (message.payload && message.payload.action === "backing-access") {
            return message.respond({returnValue: true, access: require("./db8-backing").access(require("fs"))});
        }
        if (running) return message.respond(failure("check", "busy"));
        running = true;
        fixture(name, function (uri, body, callback) {
            var timer = setTimeout(function () { complete(null, "timeout"); }, uri === ownerCheck ? 3500 : 2000);
            function complete(payload, error) {
                if (timer === null) return;
                clearTimeout(timer);
                timer = null;
                callback(payload, error);
            }
            try {
                service.call(uri, body, function (reply) { complete(reply && reply.payload); });
            } catch (error) {
                complete(null, "transport-error");
            }
        }, message.payload && message.payload.action, function (result) {
            running = false;
            message.respond(result);
        });
    });
};

module.exports = fixture;
