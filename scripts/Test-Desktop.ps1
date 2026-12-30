# Run on Windows with a desktop graphics device. Each graphics fixture owns
# its own WinRT dispatcher, so never reuse a test process across these cases.
[CmdletBinding()]
param([switch]$MeasureInstalledApps)
$ErrorActionPreference = 'Stop'
$previous = $env:SMOOTH_HOME
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $env:SMOOTH_HOME = Join-Path (Get-Location) ("target\desktop-test-" + [guid]::NewGuid().ToString('N'))
    $filters = @(
        'minimized_windows_have_a_picture_too'
        'display_profiles_render_exact_controls_and_no_stale_edit'
        'adaptive_player_real_spots_preserve_exact_volume_and_transport_sources'
        'compact_mixer_actual_spots_show_only_current_requested_dropdown'
        'ui_polish_settings_all_pages_reachable_and_layout_measure_matches_paint'
        'ui_polish_search_compact_keeps_launch_preview_and_complete_context_actions'
        'ui_polish_start_responsive_tiles_and_footer_stay_reachable'
        'private_settings_controls_render_in_both_themes'
        'private_russian_language_selector_and_glyphs'
        'private_headsetcontrol_settings_requires_explicit_consent_in_every_locale'
        'seconds_clock_status_detached_and_setting_fit_every_locale_and_dpi'
        'keyboard_settings_field_reveal_and_confirmation_keep_real_controls'
        'start_scrollbar_drags_real_page_without_overlapping_tile_actions'
        'explicit_empty_stash_has_a_drop_zone_but_todo_and_disabled_stash_do_not'
        'synthetic_com_effect_and_getdata_follow_destination_source_and_consent'
        'local_calendar_command'
        'private_live_material'
    )
    if ($MeasureInstalledApps) {
        $filters += @('settings_search_timing', 'installed_search_timing')
    }
    foreach ($filter in $filters) {
        $output = cargo test --locked --profile fast -p smooth-shell $filter -- --ignored --test-threads=1 --nocapture
        if ($LASTEXITCODE -ne 0 -or @($output | Select-String '^test result: ok\. 1 passed;').Count -ne 1) {
            $output | Write-Output
            throw "Expected one successful test for $filter"
        }
        $output | Select-String 'settings frames|queries in' | ForEach-Object { Write-Output $_.Line }
        Write-Output "PASS $filter"
    }
} finally {
    $env:SMOOTH_HOME = $previous
    Pop-Location
}
