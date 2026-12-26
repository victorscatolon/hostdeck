#!/bin/sh
set -e
cd "$HOME"
echo deck-test | vncpasswd -f > passwd
chmod 600 passwd
rm -f /tmp/.X0-lock
# The tests get the password wrong on purpose: the server must not start refusing them.
Xvnc :0 -geometry 800x600 -depth 24 -rfbauth passwd -SecurityTypes VncAuth -AlwaysShared \
  -BlacklistThreshold 1000000 -desktop portopus &
export DISPLAY=:0 LANG=C.UTF-8 PS1='> '
until xsetroot -solid '#2060c0' 2>/dev/null; do sleep 0.2; done
# Without a window manager, the pointer gives the focus. The tests count on the size of the letters.
while true; do xterm -geometry 60x20+50+50 -fn fixed -bg white -fg black -e sh; sleep 1; done &
wait %1
