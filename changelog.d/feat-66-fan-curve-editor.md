### Added

- The GUI shapes the fans. On the Tuning screen, a profile now sets who drives the fans: firmware
  control, a fixed duty, a curve, or nothing, which leaves them as they are. A curve is drawn as a
  graph whose points you drag, add by clicking empty space and remove; with the keyboard, Tab to a
  point, move it with the arrow keys (Shift moves 5), and press Insert to add one after it or
  Delete to remove it. The graph shows the driver's minimum duty as a floor, since a lower point
  runs at that duty, the critical temperature as a band where the fans run at 100 % (lowered to the
  GPU's slowdown temperature, as the service does), and a marker at the selected GPU's temperature
  and fan duty now. An Advanced section sets the curve's hysteresis, ramp-down and ramp-up rates,
  critical temperature and sensor-failure threshold, and Save keeps them in the profile. A curve
  the service would refuse, such as one with a single point or a duty past 100 %, is refused as
  you make it, in the service's own words, and the curve stays as it was (#66)

### Changed

- A fan curve whose points are out of order is reported with the point counted from one, the way
  you read the profile's `points`: the third pair is "point 3", where it used to be "point 2". This
  shows in `sol apply`, the service's replies and the GUI (#66)
