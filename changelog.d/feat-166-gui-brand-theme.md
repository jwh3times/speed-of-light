### Changed

- The tray GUI has the project's own look, in light and dark: its colours, the split S in the
  header, and icons on the tabs and the main actions. The one orange button is **Apply**, in the
  Tuning screen, and **Return to stock** has a style of its own. What the GUI does hasn't changed
  (#166)
- After an apply, each result has an icon and a colour beside its label: green for Applied, red for
  Failed, and amber for Not enforced, Rejected and Blocked. A reading the driver doesn't give
  (`n/a`) is greyed (#166)
- Buttons, boxes and pickers in the GUI are at least 36 px tall, and so are the labels of its
  checkboxes and radio buttons (#166)

### Fixed

- The GUI's **App rules** row no longer runs off the side of a narrow window (#166)
- In Windows high contrast, only the selected tab is underlined, and disabled boxes and pickers are
  greyed like disabled buttons (#166)
