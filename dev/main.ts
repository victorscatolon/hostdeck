/** Entrada só de desenvolvimento: instala o simulador de IPC e carrega o app real sem alterações. */
import { install } from "./mock/ipc";

install();
await import("../src/main");
