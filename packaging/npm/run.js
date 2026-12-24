"use strict";

// Runs the binary of this platform under the name it was called by.

var childProcess = require("child_process");
var os = require("os");
var path = require("path");

var SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP", "SIGQUIT", "SIGBREAK", "SIGUSR1", "SIGUSR2"];

function binary() {
  var id = process.platform + "-" + process.arch;
  var name = "@hsrcpay/cli-" + id;
  var file = process.platform === "win32" ? "hsrcpay.exe" : "hsrcpay";
  try {
    return path.join(path.dirname(require.resolve(name + "/package.json")), "bin", file);
  } catch (error) {
    throw new Error(
      "The package " + name + " is not installed. Your platform (" + id + ") may not be supported, or optional " +
        "dependencies were left out (--no-optional, --omit=optional). Install again with them."
    );
  }
}

// A terminal sends Ctrl-C to the program as well: passing it on would count as a second Ctrl-C.
function passOn(signal) {
  if (process.platform === "win32") return false;
  return !((signal === "SIGINT" || signal === "SIGQUIT") && process.stdin.isTTY);
}

function fail(message) {
  process.stderr.write("error: " + message + "\n");
  process.exit(1);
}

module.exports = function run(name) {
  var child;
  try {
    // argv0 is the bare name: the program answers to it, and Tab completion calls it from PATH.
    child = childProcess.spawn(binary(), process.argv.slice(2), { stdio: "inherit", argv0: name });
  } catch (error) {
    return fail(error.message);
  }

  var listeners = SIGNALS.map(function (signal) {
    var listener = function () {
      if (passOn(signal)) child.kill(signal);
    };
    process.on(signal, listener);
    return [signal, listener];
  });

  child.on("error", function (error) {
    fail("Cannot run " + name + ": " + error.message);
  });
  child.on("exit", function (code, signal) {
    listeners.forEach(function (entry) {
      process.removeListener(entry[0], entry[1]);
    });
    if (!signal) {
      process.exitCode = code;
      return;
    }
    // End the same way, so that the caller sees the signal. Node ignores some: then use the shell's number.
    process.kill(process.pid, signal);
    setTimeout(function () {
      process.exit(128 + os.constants.signals[signal]);
    }, 1000);
  });
};
