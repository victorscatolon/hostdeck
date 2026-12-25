#!/bin/sh
# For the tests, which type `color` and look at the screen: paints it red and copies a text, or green
# if the text given is the one copied.
if [ -n "$1" ]; then
  [ "$(xclip -o -selection clipboard)" = "$1" ] && xsetroot -solid '#00ff00'
else
  printf 'from the server' | xclip -selection clipboard
  xsetroot -solid '#ff0000'
fi
