### Fixed

- The GUI keeps the keyboard focus where you were working. After *Close profile*, *Dismiss* on a
  result, *Create*, *Rename* or a confirmed *Delete*, the focus used to fall back to the top of
  the window. It now goes to the nearest control: the profile picker, the screen below the result,
  the new profile's name in Tuning, the renamed profile's *Rename…*, or the next profile in the
  list. A question that closes puts the focus back on what opened it (#69)
- Screen readers hear every apply result, including a second one that reads the same as the last.
  Messages that arrive together are read together instead of one cutting off the other, and each
  question is read with its text when it opens, not only its title (#69)
- The fan-curve editor's live line reads whole degrees and percent, as the dashboard does, instead
  of numbers such as 65.261505 °C (#69)
- The GUI's tabs take Home and End, to the first and the last tab, as well as the arrow keys (#69)
