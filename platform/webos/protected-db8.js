/* Production DB8 record authority. The caller must be authenticated by the private transport. */
"use strict";

var db = "luna://com.palm.db/";
var limits = {login: 16384, trust: 32768};

function revision(value) {
    return typeof value === "number" && value > 0 && value <= 9007199254740991 && value === Math.floor(value);
}

function id(value) {
    return revision(value) || (typeof value === "string" && /^[A-Za-z0-9+/_=-]{1,128}$/.test(value));
}

function validValue(value, limit) {
    return value === null || (typeof value === "string" && value.length > 0 && Buffer.byteLength(value, "utf8") <= limit);
}

function authority(discoverProtection, call, application) {
    application = application || "com.github.depius.uxphotos";
    var owner = application + ".storage";
    var kind = owner + ":1";
    var pending = Object.create(null);
    return function (caller, request, respond) {
        var acquired = false;
        function done(result) {
            if (acquired) delete pending[request.slot];
            respond(result);
        }
        function fail(reason) { done({ok: false, error: reason}); }
        if (caller !== application) return fail("permission");
        if (!request || typeof request.slot !== "string" || !Object.prototype.hasOwnProperty.call(limits, request.slot)) return fail("invalid");
        if (request.op !== "read" && request.op !== "replace") return fail("invalid");
        if (request.op === "replace" && ((request.expected !== null && !revision(request.expected)) ||
            !validValue(request.value, limits[request.slot]))) return fail("invalid");
        if (!discoverProtection(request.slot)) return fail("unavailable");
        if (pending[request.slot]) return fail("conflict");
        pending[request.slot] = true;
        acquired = true;

        function rpc(method, body, accept) {
            call(db + method, body, function (reply) {
                if (!reply || typeof reply.returnValue !== "boolean") return fail("unavailable");
                if (!reply.returnValue) {
                    if (reply.errorCode === -3963 || reply.errorCode === -3999) return fail("permission");
                    if (reply.errorCode === -3961 && typeof reply.errorText === "string" && /^db: revision mismatch\b/.test(reply.errorText)) {
                        return fail("conflict");
                    }
                    return fail("unavailable");
                }
                accept(reply);
            });
        }

        function read(accept) {
            rpc("find", {query: {from: kind, where: [{prop: "slot", op: "=", val: request.slot}], limit: 2}}, function (reply) {
                var rows = reply.results;
                if (!Array.isArray(rows) || rows.length > 1 || reply.next) return fail("invalid");
                if (!rows.length) return accept(null);
                var row = rows[0];
                if (!row || row._kind !== kind || row.slot !== request.slot || row.version !== 1 ||
                    !id(row._id) || !revision(row._rev) || !validValue(row.value, limits[request.slot])) return fail("invalid");
                accept(row);
            });
        }

        rpc("putKind", {id: kind, owner: owner, private: true, sync: false,
            indexes: [{name: "slot", props: [{name: "slot"}]}]}, function () {
            read(function (row) {
                var current = row ? row._rev : null;
                if (request.op === "read") return done({ok: true, revision: current, value: row ? row.value : null});
                if (request.expected !== current) return fail("conflict");
                var object = {_kind: kind, slot: request.slot, version: 1, value: request.value};
                if (row) {
                    object._id = row._id;
                    object._rev = current;
                }
                // A tombstone keeps the revision so an obsolete login writer cannot resurrect it.
                rpc("put", {objects: [object]}, function (reply) {
                    var saved = Array.isArray(reply.results) && reply.results.length === 1 && reply.results[0];
                    if (!saved || !id(saved.id) || !revision(saved.rev) ||
                        (row && (saved.id !== row._id || saved.rev <= current))) return fail("invalid");
                    read(function (verified) {
                        if (!verified || verified._id !== saved.id || verified._rev !== saved.rev || verified.value !== request.value) {
                            return fail("conflict");
                        }
                        done({ok: true, revision: verified._rev});
                    });
                });
            });
        });
    };
}

module.exports = authority;
