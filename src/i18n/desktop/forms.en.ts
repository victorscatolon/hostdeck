/** Everything around remote desktops and terminal connections, except the screen itself. */
export default {
  title: "Remote access", direct: "Remote access without a host", newDesktop: "New remote desktop", newConnection: "New terminal connection", via: "Connect through",
  address: "Address", addressTunnel: "Seen from the host: 127.0.0.1 is the host itself.",
  group: { newDesktop: "New remote desktop in this group", newConnection: "New terminal connection in this group", deleteBody: "Its connections and subgroups move up one level. No connection is deleted." },
  host: { add: "Add remote desktop", name: "{name} desktop", open: "Open remote access of {name}" },
  desktop: {
    edit: "Edit remote desktop", missing: "Deleted remote desktop", open: "Open screen", openBeside: "Open beside", deleteBody: "Only this entry is deleted. The remote computer doesn't change.",
    protocol: { rdp: "RDP (Windows, xrdp)", vnc: "VNC (Linux, macOS and others)" }, domain: "Domain", usernameHint: "Leave empty if the server only asks for a password.",
    plainVnc: "VNC isn't encrypted", plainVncBody: "Anyone on the way can see the screen and what you type. Connect through an SSH host if you can.",
    viewOnly: "View only", viewOnlyHint: "Shows the screen without sending keyboard or mouse.", clipboard: "Share copied text", clipboardHint: "Text copied on one side can be pasted on the other.",
    audio: "Play sound", audioHint: "Brings the sound of the remote computer here.",
    importRdp: "Import .rdp file", rdpFile: "Remote Desktop file", imported: "Filled in from {name}. Check it before saving.",
  },
  connection: {
    edit: "Edit terminal connection", missing: "Deleted connection", saved: "Saved connections", open: "Open terminal", openBeside: "Terminal beside", editNamed: "Edit {name}", deleteNamed: "Delete {name}", deleteBody: "Only this entry is deleted.",
    kindLabel: "Type", kind: { telnet: "Telnet", serial: "Serial port" },
    plainTelnet: "Telnet isn't encrypted", plainTelnetBody: "Anyone on the way can read everything, including passwords. Connect through an SSH host if you can.",
    port: "Port on this computer", portHint: "Stays on this computer and never syncs, because the same adapter has another name elsewhere.", portNone: "Choose later", portAway: "{name} (not connected)", portLoading: "Looking for ports",
    baudRate: "Speed (baud)", baudInvalid: "Use a whole number above 0.", dataBits: "Data bits", stopBits: "Stop bits", parityLabel: "Parity", parity: { none: "None", odd: "Odd", even: "Even" },
    flowLabel: "Flow control", flow: { none: "None", software: "Software (XON/XOFF)", hardware: "Hardware (RTS/CTS)" },
    noPort: "The serial port isn't available", noPortBody: "Choose the port this connection uses on this computer, or plug the adapter in and try again.", choosePort: "Choose port",
    noFiles: "This connection can't receive files", noFilesBody: "Only text can be pasted here.",
  },
  pick: { other: "Type another", list: "Choose from the list" },
  x11: {
    label: "Open graphical programs here (X11)", hint: "Windows of programs on this host open on this computer. Turn it on only for servers you trust: a hostile one can read the keys and the screen of your other X programs.",
    applies: "Applies to terminals opened from now on.", checking: "Looking for an X server on this computer", ok: "X server found.", missing: "No X server answered on this computer",
    install: { windows: "Install VcXsrv and start it before opening the terminal.", mac: "Install XQuartz, sign in to the system again and open it before the terminal.", linux: "Open Portopus inside a graphical session with X11 or XWayland." },
  },
};
