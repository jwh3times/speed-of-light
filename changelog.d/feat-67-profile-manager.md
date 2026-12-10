### Added

- The GUI manages your profiles. A new Profiles tab lists every profile in your profile folder
  (`%APPDATA%\SpeedOfLight\profiles`), including any that are invalid, with the reason. From there
  you can create, rename, duplicate, delete and apply them.
  - A new profile targets the GPU you have selected, and opens in the Tuning tab.
  - Delete asks first.
  - Renaming a file you edited by hand asks before rewriting it in the GUI's format. *Save a
    renamed copy* keeps the original as it is.
  - Apply applies the saved file, not an open draft's unsaved changes.

  The tray menu has an *Apply profile* submenu with the same profiles. It applies without opening
  the window, unless it needs to ask which GPUs to apply to, or the profile isn't fully applied,
  or it can't be applied; then the window opens to show why (#67)
- The GUI can change the service's startup profile and install the service. Each of these
  actions runs one `sol-service` command behind a single administrator (UAC) prompt; the GUI
  itself never runs elevated.
  - *Use at startup* makes a profile the one the service applies every time it starts, from the
    next start. If the service's policy caps would refuse part of the profile, the GUI warns you
    first, in the service's own words.
  - *Clear startup profile* returns the GPUs to stock from the next start.
  - When the service isn't installed, the banner offers *Install the service*. It runs the
    `sol-service.exe` shipped beside the GUI.

  The dashboard's startup line names which of your profiles is the startup profile. The service
  keeps its own copy, so after editing that profile, use *Use at startup* again for the change to
  apply at startup. If an action fails, or you decline the prompt, the window says that nothing
  changed. When the command itself fails, it also gives the command to run as an administrator
  to see why (#67)
- The GUI can start when you log in. The option is on the Profiles tab and is off unless you
  turn it on. It applies only to your Windows account, and it starts the GUI in the tray with no
  window. The new `--background` option does the same by hand (#67)
