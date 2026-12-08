### Changed

- The GUI will be a Tauri app (ADR 0004). A footprint spike, judged on gates set before measuring,
  found Tauri at about 6 MiB and zero GPU use with its window closed, against about 150 MiB for
  WinUI 3. The ADR also sets the constraints the GUI's spec inherits. The roadmap and the PRD mark
  the decision made, and the glossary defines the GUI.
