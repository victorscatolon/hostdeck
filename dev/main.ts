/** Development-only entry: installs the IPC simulator and loads the real app unchanged. */
import { install } from "./mock/ipc";

install();
await import("../src/main");
