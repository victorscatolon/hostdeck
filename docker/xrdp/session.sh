#!/bin/sh
# Without a window manager, the keyboard goes to the window under the pointer.
xsetroot -solid '#0000ff'
exec xterm -geometry 40x10+20+20 -bg black -fg white
