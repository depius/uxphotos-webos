"use strict";

var path = require("path").posix || require("path");
var config = "/etc/palm/db8/maindb.conf";
var main = "/var/db/main";

function trusted(fs, target, directory) {
    var status = fs.lstatSync(target);
    if (status.uid !== 0 || (status.mode & 18) ||
        !(directory ? status.isDirectory() : status.isFile())) {
        var error = new Error("unprotected DB8 path");
        error.code = "UX_DB8_UNPROTECTED";
        throw error;
    }
    return status;
}

function parents(fs, target) {
    for (var dir = path.dirname(target); ; dir = path.dirname(dir)) {
        trusted(fs, dir, true);
        if (dir === "/") break;
    }
}

function protection(fs) {
    try {
        var daemons = [];
        fs.readdirSync("/proc").forEach(function (pid) {
            if (!/^\d+$/.test(pid)) return;
            var proc = "/proc/" + pid;
            try {
                if (!/^Uid:[\t ]+0[\t ]+0[\t ]+0[\t ]+0$/m.test(fs.readFileSync(proc + "/status", "utf8"))) return;
                var args = fs.readFileSync(proc + "/cmdline", "utf8").split("\0");
                if (!/^\/usr\/s?bin\/mojodb-luna$/.test(args[0]) || args[3]) return;
                if (args[1] === "/var/db" && args[2] === "/var/db") daemons.push("/var/db");
                else if (args[1] === "-c" && args[2] === config) daemons.push(main);
            } catch (error) { /* Ordinary processes can exit while procfs is scanned. */ }
        });
        if (daemons.length !== 1) return "db8-main-unidentified";
        var directory = daemons[0];
        if (directory === main) {
            parents(fs, config);
            if (trusted(fs, config, false).size > 65536) return "db8-main-config-unverified";
            var settings = JSON.parse(fs.readFileSync(config, "utf8")).db;
            if (!settings || settings.path !== main || settings.service_name !== "com.palm.db") {
                return "db8-main-config-unverified";
            }
        }
        parents(fs, directory);
        var root = trusted(fs, directory, true);
        if (!(root.mode & 63)) return directory === main ? "integrity-only" : "protected";

        // A visible LevelDB store must also protect its files from direct writes.
        // Reject unfamiliar entries and directory layouts instead of guessing.
        if (directory !== main) return "db8-layout-unverified";
        var entries = fs.readdirSync(directory);
        if (entries.length > 4096 || entries.indexOf("LOCK") < 0 ||
            !entries.some(function (name) { return /^MANIFEST-[0-9]+$/.test(name); })) return "db8-layout-unverified";
        for (var index = 0; index < entries.length; index++) {
            var name = entries[index];
            if (!/^(CURRENT|LOCK|LOG(?:\.old)?|_ldblock|MANIFEST-[0-9]+|[0-9]+\.(?:ldb|sst|log|dbtmp))$/.test(name)) return "db8-layout-unverified";
            try {
                trusted(fs, path.join(directory, name), false);
            } catch (error) {
                if (error.code !== "ENOENT") throw error; // Compaction can retire files.
            }
        }
        return "integrity-only";
    } catch (error) {
        if (error.code === "UX_DB8_UNPROTECTED") return "db8-unprotected";
        if (error.code === "ENOENT" || error.code === "EACCES" || error.code === "EPERM") {
            return "db8-metadata-inaccessible";
        }
        return "db8-metadata-unavailable";
    }
}

function access(fs) {
    var constants = require("constants");
    var result = {pid: process.pid, uid: process.getuid(), gid: process.getgid(), mount: "unavailable", directory: "unavailable", readOpen: {}};
    try { result.mount = fs.readlinkSync("/proc/self/ns/mnt"); } catch (error) { /* procfs may be hidden. */ }
    try {
        var temp = fs.lstatSync("/tmp");
        result.tmp = {device: temp.dev, inode: temp.ino, uid: temp.uid, mode: temp.mode & 4095};
    } catch (error) { result.tmp = error.code || "unavailable"; }
    if (typeof constants.O_NOFOLLOW !== "number" || typeof constants.O_NONBLOCK !== "number") return result;
    var files = ["LOCK"];
    try {
        files = files.concat(fs.readdirSync(main).filter(function (name) {
            return /^(MANIFEST-[0-9]+|[0-9]+\.(?:ldb|sst|log))$/.test(name);
        }).slice(0, 64));
        result.directory = "visible";
    } catch (error) { result.directory = error.code || "unavailable"; }
    files.forEach(function (name) {
        var outcome;
        try {
            var descriptor = fs.openSync(path.join(main, name), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
            try {
                outcome = fs.fstatSync(descriptor).isFile() ? "allowed" : "not-regular";
            } finally { fs.closeSync(descriptor); }
        } catch (error) { outcome = error.code || "unavailable"; }
        if (name === "LOCK") result.lockReadOpen = outcome;
        else result.readOpen[outcome] = (result.readOpen[outcome] || 0) + 1;
    });
    return result;
}

module.exports = {protection: protection, access: access};
