KiCad Smart Router - places components and routes tracks, for KiCad 10

WINDOWS  1. Extract this whole .zip to a folder.
         2. Double-click install.cmd.
         3. Follow the steps it prints.
LINUX    Run ./install.sh

INSTALLING BY HAND (if you prefer not to run the script)
Copy the folder kicad_smart_router into  Documents\KiCad\10.0\plugins
(create "plugins" if it is not there; on Linux: ~/.local/share/kicad/10.0/plugins).
Then in KiCad: Preferences > Plugins, tick "Enable KiCad API", and restart KiCad.
If Windows blocks the engine, right-click the .zip before extracting > Properties > Unblock.

BEFORE USING IT ON A BOARD OF YOURS
- Work on a copy of the project the first times.
- LOCK connectors, switches, LEDs and anything that must match an enclosure: the engine moves
  whatever is unlocked.
- Routing replaces every unlocked track and via.
- Nothing changes until you press Apply. One Ctrl+Z undoes it, and a backup is written to
  .kicad-smart-router-backups inside the project folder.
- Dense boards can take several minutes and may stay partly unrouted (this is reported).

IF IT DOES NOT START
Send the file kicad-smart-router.log from your temporary folder (%TEMP% on Windows).
