#!/bin/sh
# What a previous run left behind stops the daemons.
rm -f /run/xrdp/*.pid
mkdir -p /run/xrdp /tmp/.X11-unix && chmod 1777 /tmp/.X11-unix
xrdp-sesman
exec xrdp --nodaemon
