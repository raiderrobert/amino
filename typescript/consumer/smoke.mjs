/** Loads each entry point of the installed package in Node and runs the checks against it. */
import { check } from "./checks.mjs";

check("default", await import("@raiderrobert/amino"), true);
check("browser", await import("@raiderrobert/amino/browser"), true);
check("validator", await import("@raiderrobert/amino/validator"), false);
console.log(`node ${process.version}: every entry point loads and works`);
