# Safety

Speed of Light changes power, clocks and fans on hardware that costs hundreds or thousands of
dollars. This page lists what the code guarantees, and which test fails if a guarantee breaks.
Change an invariant only alongside its test.

## Writes

| Invariant | Where | Guarded by |
| --- | --- | --- |
| The service distinguishes explicit GPU loss from unavailable sensors, even when the error text matches | NVIDIA UUID lookup and `Service::gpu_loss` | `tests::only_a_missing_known_uuid_turns_not_found_into_loss`, `service::service_distinguishes_gpu_loss_on_reads_from_a_missing_sensor` |
| GPU loss interrupts the current tuning or reset plan. Earlier confirmed results stand, and a write interrupted during verification stays uncertain without a retry | `tuner::execute_with_loss`, `tuner::reset_with_loss` | `service::lost_power_verification_does_not_report_a_curve_as_applied`, `service::lost_fan_readback_is_uncertain_and_never_retried`, `service::reset_preserves_confirmed_items_and_the_stage_of_loss` |
| Fan recovery targets only the selected GPU and preserves power and clocks, even with rejected config | `GuiCore::return_fans` | `recovery::rejected_config_allows_selected_fans_and_separate_stock_recovery` |
| A lost reply to a manual write triggers a status refresh without resending the write | `GuiCore::write_once` | `recovery::a_lost_write_reply_refreshes_status_without_repeating_the_write` |
| A delayed window action cannot answer a replacement question or recover a different GPU | `GuiCore::answer_shown`, `GuiCore::displayed_gpu` | `recovery::a_delayed_confirmation_cannot_authorize_a_new_tray_question`, `recovery::recovery_rejects_a_click_for_a_gpu_that_disappeared` |
| A write confirmation cannot outlive its connection or policy, or authorize a different profile from the tray | `GuiCore::read_status`, `GuiCore::ask_or_apply` | `recovery::a_restart_or_disconnect_drops_multi_gpu_consent_but_keeps_local_questions`, `recovery::changed_policy_cancels_opt_in_and_invalid_policy_blocks_all_apply_paths`, `tuning::tray_apply_cannot_replace_the_profile_awaiting_one_time_consent` |
| Out-of-range values are rejected before anything is written (driver range and user policy) | `tuner::plan` | `tuner::tests::out_of_range_values_are_rejected_before_writing`, `policy_caps_apply_inside_the_driver_range` |
| Writes on an unverified driver/arch are blocked unless the user opts in | `tuner::compat_gate` | `tuner::tests::unverified_drivers_are_blocked_by_default`, `service::unverified_writes_are_blocked_unless_the_request_opts_in` |
| Known-broken combinations are blocked even with the opt-in | `compat::lookup` (broken beats verified) | `tuner::tests::known_broken_is_blocked_even_when_unverified_is_allowed`, `compat::tests::broken_beats_verified_and_ranges_are_inclusive` |
| The GUI offers *Apply anyway* only for an item blocked as `unverified`, never for one known to be broken; it asks first, naming the risk, and sends the opt-in on that one request to that one GPU, so nothing remembers it | `sol-gui` `GuiCore::apply_anyway` (the `cause` of protocol 4) | `sol-gui` `tuning::apply_anyway_asks_naming_the_risk_then_applies_that_once`, `tuning::an_item_known_broken_never_offers_apply_anyway`, `tuning::cancelling_apply_anyway_writes_nothing` |
| The tuner checks accepted power, clock and fixed-duty writes by reading them back. It reports accepted-but-ignored writes as `NotEnforced`. A fan write is read back as the driver's target where the driver reports one, because the fans' own speed lags while they spin up; a driver that ignores the write keeps its own target | `tuner::perform` (`verify_fan_duty`) | `tuner::tests::accepted_but_ignored_writes_are_not_enforced`, `tuner::tests::an_ignored_fan_write_is_caught_by_the_target_while_the_fans_ramp`, `tuner::tests::a_fan_write_is_not_reported_unenforced_while_the_fans_ramp`, and on recorded evidence `sol-core` `regressions::an_accepted_but_ignored_power_limit_is_reported_not_enforced`, `regressions::a_fan_target_the_driver_reports_is_applied_while_the_fans_still_spin_up` |
| Returning to stock is never blocked by the matrix, whether a full reset or only handing the fans back to firmware (`sol fan auto`) | `tuner::reset`, `tuner::execute` (`FansAuto` skips the gate) | `tuner::tests::reset_restores_stock_and_verifies_it`, `tuner::tests::handing_fans_back_to_firmware_is_never_blocked_by_the_matrix`, `service::reset_returns_to_stock`, `service::sol_fan_auto_returns_fans_to_firmware_on_an_unverified_gpu_while_the_config_is_rejected`, `sol-gui` `tuning::return_to_stock_works_even_where_tuning_is_known_broken` |
| Uninstall returns every GPU to stock, and says so when it can't | `reset_to_stock` | `service::uninstall_returns_every_gpu_to_stock`, `service::uninstall_reports_a_gpu_it_could_not_reset` |
| Uninstalling a `--simulate` install writes to no real GPU, whichever version registered it; any other (or unreadable) install is reset | `registration::uninstall_resets_real_gpus` | `registration::tests::uninstalling_a_simulated_install_touches_no_real_gpu` |
| Policy caps bind the startup profile and every client's request, and no request loosens them; a setting over a cap is refused, not lowered | `ServiceOptions::policy`, used by `Service::apply` | `service::policy_caps_bind_the_startup_profile_and_every_request` |
| A service config with an unknown key or an out-of-range value is rejected | `config::ServiceConfig::from_toml` | `config::tests::a_config_that_is_wrong_is_rejected_naming_what_is_wrong`, `config::tests::install_refuses_a_service_config_that_is_not_valid` |
| A failed existence check cannot select uncapped defaults. Only the service log receives raw rejection details. | `config::load_installed`, `Loaded::into_startup`, `Service::writes_blocked` | `config::tests::a_failure_to_check_existence_never_selects_uncapped_defaults`, `service::rejected_config_details_stay_in_the_log_for_every_cause` |
| The running policy preserves its origin and explicit overrides independently of device discovery, later file edits and one-time consent | `Service::write_policy` | `service::installed_policy_keeps_its_origin_and_caps_even_without_devices`, `service::console_policy_records_explicit_flags_even_when_redundant`, `service::policy_caps_bind_the_startup_profile_and_every_request` |
| Tuning requires a valid policy on the current connection. Monitoring remains available if the policy is missing or contradictory. | `protocol::decode_policy`, CLI `call`, GUI `Connection::call` | `protocol::tests::invalid_policy_never_grants_tuning_or_hides_monitoring`, `handshake::invalid_policy_reports_failure_and_stops_tuning_but_watch_keeps_telemetry`, `core::bad_policy_keeps_readings_and_blocks_tuning_even_after_a_healthy_poll`, `core::reconnect_requires_a_fresh_policy_before_tuning` |
| Rejection remains visible without GPUs, after guard clearance and through invalid or disconnected status until a healthy policy arrives. | `GuiCore::read_status`, `View::show_warning` | `core::dashboard_shows_the_service_policy_even_without_gpus`, `core::rejection_outlasts_guard_clear_and_disconnect_until_a_healthy_status`, `core::invalid_status_is_distinct_from_a_rejection_and_cannot_clear_one` |
| A rejected service config (untrusted, unreadable or invalid) blocks every write except a return to stock, and never falls back to the defaults' missing caps ([ADR 0003](adr/0003-a-bad-service-config-blocks-every-write.md)) | `config::load_installed` + `Service::handle` / `Service::startup` | `service::a_rejected_service_config_blocks_every_write_except_a_return_to_stock`, `config::tests::a_service_config_others_could_change_is_rejected_even_when_it_is_valid`, `config::tests::an_invalid_service_config_is_rejected_naming_the_file_and_the_problem` |
| The installed service applies no startup profile a non-administrator could have changed | `trust::untrusted_reason` + `Service::startup`, `host::stored_startup_profile` (the installed service's start and each `status` read of its next start) | `trust::tests::a_file_users_can_write_is_exposed`, `trust::tests::a_profile_owned_by_a_standard_user_is_not_trusted_even_if_its_entries_are_locked_down`, `trust::tests::a_file_in_a_folder_users_can_write_is_exposed_even_if_the_file_is_locked_down`, `trust::tests::a_profile_only_administrators_can_change_is_trusted`, `service::a_rejected_startup_profile_is_not_applied_and_a_notice_says_why`, `service::the_installed_service_reads_its_stored_startup_profile_only_when_administrators_own_it` (covers the loader the start and the next-start report share, not their call sites in `winsvc::run_service` and `host::run`) |
| A startup profile `install` or `set-startup-profile` stages is checked (read, parsed, validated) before anything changes, so a bad file leaves the current one, and is stored where only administrators can change it | `startup_profile::check`, `Staging::store` | `startup_profile::tests::a_file_that_is_missing_or_isnt_a_valid_profile_changes_nothing_and_says_why`, `startup_profile::tests::a_good_file_is_stored_where_only_administrators_can_change_it`, `startup_profile::tests::clearing_removes_the_startup_profile_and_clearing_none_is_fine` (unelevated, so they store without `take_back`; the elevated path, which takes the folder back first and makes Administrators the owner, is checked by the [acceptance run](testing.md#service-acceptance-run-manual-elevated-simulated-gpus)) |
| The GUI never runs elevated: its *Use at startup* and *Clear* run `set-startup-profile` of the installed, administrator-only `sol-service.exe`, never a copy a standard user could replace, so a profile reaches the service only through that command's checks | `sol-gui` `GuiCore::use_at_startup`, `GuiCore::clear_startup_profile` (`Platform::installed_service`) | `sol-gui` `profiles::use_at_startup_runs_the_installed_services_set_startup_profile_on_the_file`, `profiles::clear_runs_set_startup_profile_clear` (the UAC prompt itself is in the GUI's manual smoke checklist) |
| `install` and `set-startup-profile` take the state folder back from whoever created it | `trust::harden_dir` | `trust::tests::hardening_a_folder_protects_it_and_clears_explicit_entries_below_it` (the owner change needs elevation: checked by the [acceptance run](testing.md#service-acceptance-run-manual-elevated-simulated-gpus)) |
| The startup profile waits for a GPU that is ready, and nothing touches a GPU before it is found | `Service::new` / `Service::tick` | `service::the_startup_profile_waits_for_a_gpu_that_is_not_ready_yet` |
| Profiles with unknown keys are rejected (a typo must not silently do nothing) | `profile` (`deny_unknown_fields`) | `profile::tests::rejects_typos` |

## Fans

| Invariant | Where | Guarded by |
| --- | --- | --- |
| After GPU loss, the old curve stops. For a GPU known to have fans, the service attempts firmware handback on each successful telemetry poll until it succeeds, and at shutdown if still pending | `Managed::record_loss`, `Service::tick`, `Service::shutdown` | `service::unverified_fan_write_requires_handback_on_shutdown`, `service::interrupted_reset_retires_the_curve_and_retries_only_handback`, `service::loss_on_a_fanless_gpu_does_not_schedule_a_fan_write` |
| NVIDIA handback attempts every fan and preserves loss alongside other failures. The service records explicit loss immediately, including during automatic fan operations | `hand_back_fans`, `Service::gpu_loss` | `tests::handback_reports_loss_even_after_an_earlier_error_and_attempts_every_fan`, `service::automatic_fan_operations_surface_loss_immediately` |
| Duty is always in 0..=100; a non-finite value becomes 100 % | `units::Percent` | `units::tests::*` |
| Curves must be monotonic (duty never falls as temperature rises) | `FanCurve::new` | `fan::tests::rejects_bad_curves` |
| Output is never below the curve at the current temperature | `FanController::update` | property test `output_in_range_and_never_below_curve` |
| At or above the critical temperature, 100 % immediately | `FanController::update` | `critical_temp_forces_full_speed`, property test |
| A curve's critical temp is capped at the firmware slowdown point | `tuner::curve_tuning` (called by `tuner::plan`) | `tuner::tests::curve_critical_temp_is_capped_at_firmware_slowdown` |
| Sensor lost for N ticks: hand back to firmware | `FanController::update` + service | `fan::tests::sensor_failure_hands_back_to_firmware`, `service::curve_hands_back_to_firmware_when_the_sensor_dies`, and on recorded evidence `sol-service` `regressions::a_fan_curve_hands_the_fans_back_to_firmware_once_the_sensor_stays_silent` |
| Repeated failed fan writes: hand back to firmware | service tick | `service::curve_hands_back_to_firmware_after_repeated_write_failures` |
| A fixed duty is overridden before thermal slowdown | service tick (`FIXED_FAN_WATCHDOG_MARGIN`) | `service::a_too_quiet_fixed_fan_is_handed_back_to_firmware_before_slowdown` |
| A curve actually keeps a loaded GPU cool (closed-loop, simulated physics) | service + sim | `service::fan_curve_keeps_a_loaded_gpu_out_of_thermal_slowdown` |
| Requested duty below the driver minimum is *raised*, never lowered | `FanCaps::clamp` | `tuner::tests::fixed_fan_is_raised_to_driver_minimum` |
| Service start takes fans back to firmware (a previous instance may have died mid-curve) | `Service::new` | `service::startup_takes_fans_back_from_a_dead_previous_instance` |
| Graceful stop hands fans back to firmware, whether it comes from Ctrl+C, a Windows stop request or system shutdown | `Service::shutdown`, reached from `host::run` | `service::graceful_shutdown_returns_fans_and_disarms_the_guard` (the Windows stop path: [acceptance run](testing.md#service-acceptance-run-manual-elevated-simulated-gpus)) |
| A killed service is restarted within seconds, and its startup takeover hands the fans back | `registration::registration` (recovery actions) | `registration::tests::a_dead_service_is_restarted_within_seconds_every_time` |
| Another tuning tool that starts later is reported, and the service keeps driving its fans | `Service::tick` | `service::a_tuning_tool_started_after_the_service_gets_a_notice_and_fan_writes_continue`, `service::a_tuning_tool_seen_before_the_gpu_is_ready_is_reported_on_the_gpu_found_later` |
| A console `run` doesn't open real GPUs while the installed service owns them (its startup takeover would pull the fans off the service's curve) | `winsvc::console_may_open_real_gpus` | `winsvc::tests::a_console_run_refuses_real_gpus_while_the_installed_service_owns_them` |

Two `sol-gui` tests also check firmware handback after sensor loss, repeated write
failures and shutdown in the [integrated simulation](testing.md#integrated-simulation-and-cooling-isolation).
`frame_isolation::cooling_and_tuning_finish_while_the_collector_is_still_blocked`
holds a collector until shutdown finishes.
`frame_isolation::four_targets_and_source_failures_preserve_the_control_trace`
compares the Dashboard readings with monitoring off and on.

The safety tests were mutation-checked. Disabling the fixed-fan watchdog, or letting
hysteresis drop below the curve, makes them fail.

## Crash guard

A profile that touches power or clocks arms a sentinel file in the state directory. It
disarms after the stability window (default 120 s), or on graceful shutdown. If the sentinel
is present at start, the startup profile is skipped, and `status` reports it skipped by the
crash guard. `sol guard clear` removes the sentinel; the profile applies again at the next start,
not at the clear. That includes a restart after the service itself was killed inside the window:
it can't tell that from a PC crash, and skipping fails safe. Guarded by
`service::crash_guard_blocks_the_startup_profile_after_a_crash` and
`service::guard_disarms_once_the_stability_window_passes`. An unreadable sentinel counts as
tripped (`crashguard::tests::corrupt_sentinel_still_counts_as_armed`).

## Selftest

`sol selftest --write` writes through `tuner::write_and_verify` directly, because it produces
the matrix's evidence (rule 1 in `AGENTS.md`). Each step changes one control and then restores
it, whatever the change did.

| Invariant | Where | Guarded by |
| --- | --- | --- |
| A step once begun always reaches its restore. Ctrl+C or Ctrl+Break is honoured only between steps, so no change starts after it; a second press only warns | `selftest::run_steps`, `selftest::stop_key_pressed` | `selftest::tests::cancelling_during_a_step_finishes_its_restore_and_makes_no_other_change`, `selftest::tests::cancelled_before_the_first_step_it_changes_nothing`, `selftest::tests::every_stop_key_lets_the_step_finish_and_the_later_ones_say_to_wait`, `selftest::tests::a_change_the_driver_refuses_is_still_followed_by_its_restore` |
| Whatever observes the run (the recorder, #154) can fail or panic without stopping a step or changing what it found; its failures are reported apart from the device's results | `selftest::Observed` | `selftest::tests::an_observer_that_fails_every_call_changes_no_result`, `selftest::tests::an_observer_that_panics_on_a_change_or_its_restore_is_reported_and_restoring_goes_on` |
| A restore that fails, even with a cancel and an observer failure at the same moment, is attempted and reported, and the run fails: a failure outranks a cancel | `selftest::run_steps`, `selftest::report`, `selftest::exit_code` | `selftest::tests::a_restore_that_fails_while_cancelling_and_observing_fail_is_attempted_and_reported`, `selftest::tests::a_failed_restore_outranks_the_cancel_in_the_report_and_the_exit_code` |
| A cancelled run prints no matrix entries, since its evidence is incomplete; settings that can't be read afterwards are reported unknown, never as restored | `selftest::report` | `selftest::tests::a_cancelled_run_reports_what_ran_and_no_matrix_entries`, `selftest::tests::settings_that_cant_be_read_afterwards_are_reported_unknown_and_fail` |
| Recording a selftest (`--record`) makes no call of its own and confirms nothing: it needs `--write`, its destination is checked new before the first change, and the selftest makes the same calls with or without it | `selftest::selftest`, `selftest::Destination`, `selftest::test_and_record` | `tests/selftest.rs::recording_alone_confirms_nothing_and_writes_nothing`, `tests/selftest.rs::an_existing_destination_is_refused_before_any_change`, `selftest::tests::a_recorded_selftest_makes_the_same_calls_and_replays_to_the_same_results` |
| A recording that fills up or can't be saved hides no failed restore: every restore is still attempted and reported, and the run fails on it before it reports the lost recording. A full recording leaves the selftest's report as it was | `selftest::save`, `selftest::tell_recorded`, `selftest::exit_code` | `selftest::tests::a_recording_that_cant_be_saved_hides_no_failed_restore`, `selftest::tests::a_full_recorder_refuses_every_call_and_changes_no_result` |

These tests run on simulated GPUs. They call the stop-key handler directly; the real keypress
reaching it, through `signals::on_stop_keys`, is checked by hand on a real GPU (#181).

## Server identity

An impostor on the pipe could report fans under control that nothing drives. Clients refuse it
before they send anything ([ADR 0006](adr/0006-clients-trust-only-an-admin-owned-pipe.md)).

| Invariant | Where | Guarded by |
| --- | --- | --- |
| On the default pipe a client trusts only a pipe SYSTEM or Administrators owns; a custom pipe may also be owned by the client's own account; anything else is an impostor | `identity::is_genuine` | `identity::tests::the_default_pipe_trusts_only_system_and_administrators`, `identity::tests::a_custom_pipe_also_trusts_the_clients_own_user` |
| An impostor gets nothing, not even the handshake, and every client built on `sol-ipc` checks | `pipe::open` (`check_server`) | `pipe::tests::a_pipe_the_client_owns_is_refused_as_the_default_pipe_and_nothing_reaches_it`, `pipe::tests::a_pipe_the_client_owns_is_trusted_as_a_custom_pipe` |
| After the pipe owner check, the CLI sends only `Hello` until the service replies with a matching protocol version | `sol-cli` `connect` | `handshake::one_shot_commands_require_a_matching_handshake_before_reading_or_writing`, `handshake::watch_requires_a_matching_handshake_then_streams_only_telemetry` |
| A server can identify its client but never act as it | `pipe::open_stream` (QoS) | `pipe::tests::a_server_can_identify_its_client_but_never_act_as_it` |
| An elevated server owns its pipe as Administrators, whatever the local default-owner policy | `pipe::server_sddl`, `win::owns_as_administrators` | `pipe::tests::an_elevated_server_owns_its_pipe_as_administrators_and_keeps_the_same_dacl`, `pipe::tests::a_server_owns_its_pipe_as_administrators_exactly_when_it_runs_elevated` (the first pins the explicit `O:BA`; the second checks a real pipe's owner end to end, but can't tell an explicit owner from a default one where the policy already makes it Administrators, and runs only one side of the rule per machine; the real LocalSystem service: [acceptance run](testing.md#service-acceptance-run-manual-elevated-simulated-gpus)) |
| An impostor's own words are never shown; the user is told which process holds the pipe | `sol-cli` `open_error`, `sol-gui` `pipe::unreachable` and `Unreachable::Impostor` | `sol-cli` `tests::an_impostor_is_refused_in_its_own_words_alone`, `sol-gui` `pipe::tests::a_refused_server_is_shown_as_an_impostor_without_asking_windows_about_the_service`, `core::an_impostor_on_the_pipe_is_named_with_no_install_offered_and_the_gui_connects_once_it_is_gone` |

## App rules

The tray GUI switches to an application's profile while it runs
([ADR 0007](adr/0007-the-gui-switches-profiles-for-applications.md)). Each switch is an ordinary
`ApplyProfile`, so the service checks it like any other write; these keep the switching itself
from working against the user.

| Invariant | Where | Guarded by |
| --- | --- | --- |
| A change by hand wins: applying a profile or returning to stock, from any client, ends the switch, and the application's exit then changes nothing. It holds while the GUI stays connected: a reconnect checks from scratch, so an application still running is switched for again | `GuiCore::check_apps`, `Switcher::step_aside`, `Switcher::connected` | `apps::applying_a_profile_or_returning_to_stock_by_hand_ends_the_switch_and_the_exit_changes_nothing`, `apps::a_change_another_client_makes_ends_the_switch_too` (the reconnect: `apps::a_reconnect_checks_from_scratch_even_after_a_change_by_hand`) |
| A tripped crash guard pauses switching until it is cleared, so a profile that just failed isn't applied again by a rule | `GuiCore::check_apps` | `apps::switching_pauses_while_the_crash_guard_is_tripped_and_resumes_once_it_is_cleared` |
| An automatic switch never allows an unverified write, and never offers to apply one anyway | `GuiCore::switch_to` | `apps::an_automatic_switch_never_lets_an_unverified_write_through_and_says_it_was_partial` |
| Quitting tries to restore a current switch only while permitted. A missing earlier profile falls back to stock. | `GuiCore::end_switch`, `GuiCore::switch_back` | `apps::quitting_during_a_switch_switches_back_first`, `apps::the_gpus_go_back_to_stock_and_say_why_when_the_earlier_profile_is_gone`, `apps::gpus_with_different_profiles_before_the_switch_go_back_to_stock` |
| Invalid policy, rejection or a tripped guard stops automatic writes, including each reset and restoration on disable or shutdown. | `GuiCore::switching_devices` | `apps::invalid_policy_prevents_automatic_reset_and_restoration_even_at_shutdown`, `apps::a_guard_between_gpu_resets_stops_the_rest_of_the_restoration`, `apps::clearing_the_guard_does_not_resume_rejected_rules_and_only_live_apps_resume` |
| Recovery considers current applications and discards stale work. | `GuiCore::read_status`, `GuiCore::check_apps`, `Switcher::interrupt` | `apps::disabling_offline_discards_the_restoration_instead_of_replaying_it_on_reconnect`, `apps::recovery_checks_which_apps_are_still_running_after_status_arrives`, `apps::nothing_switches_while_the_service_cant_be_reached_and_it_catches_up_on_reconnect` |
| A manual reset during a pause stands on the same connection, including a reset by another client. | `Switcher::step_aside`, `Switcher::reconciled` | `apps::a_manual_reset_while_paused_stands_when_policy_recovers`, `apps::another_clients_reset_during_a_pause_stands_after_recovery` |
| A fresh launch uses the saved profile even if the startup profile has the same name or the application restarted while switching was off. | `Switcher::observe`, `GuiCore::switch_to` | `apps::a_new_launch_applies_the_saved_profile_even_when_startup_has_the_same_name`, `apps::a_game_that_exited_and_restarted_while_disabled_gets_a_fresh_switch` |
| A lost write reply cannot trigger a repeat on the next application check. | `Switcher::lost_reply`, `Switcher::wanted` | `recovery::a_lost_automatic_apply_is_not_replayed_even_if_status_shows_stock` |

## Known gaps

A gap with work planned names its issue or says it's on the [roadmap](../ROADMAP.md). The rest are
accepted limits:

- **Killed between restarts.** If the installed service is killed while a curve or fixed duty is
  active, the fans stay at the last duty for the seconds until Windows restarts it (2 s, 2 s,
  then 10 s for each later failure) and its startup takeover hands them back. A console
  `sol-service run` isn't restarted at all. The GPU's own firmware thermal protection
  (slowdown/shutdown) still applies throughout.
- **A killed GUI during a switch.** If the tray GUI is killed or crashes while an app rule's
  profile is applied, that profile stays until something else changes it, as a profile applied by
  hand does. Quitting from the tray attempts to restore the previous settings only if the
  switch still holds and the service permits it.
- **A selftest ended by force.** Closing the console window, ending `sol` from Task Manager, a
  crash or a power cut can stop a selftest between a change and its restore, leaving that test
  setting (a power limit 5 or 10 % below default, a core offset 15 MHz or a memory offset 50 MHz
  from where it was, or a fixed fan duty) applied until something changes it. `sol probe` shows
  it, and `sol reset` through the service returns to stock. Only Ctrl+C and Ctrl+Break wait for
  the restore.
- **GPU lost while running.** The service can detect loss and attempt [fan handback](#fans)
  through the existing device handle. It does not rediscover the card or enforce the
  [recovery hold](adr/0014-require-explicit-clearance-after-gpu-loss.md) yet (#32).
- **Sleep and resume.** Nobody has checked yet whether power and clock settings survive sleep
  (#33).
- **Clock offsets are not stability-tested.** The tool verifies that the driver applied an
  offset, not that the GPU is stable at it. A built-in stability test is on the roadmap.
