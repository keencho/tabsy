# ssm-core 공개 API 요약

거의 전부 `Paths { home }` 메서드. 앱은 `Paths::detect()?` 하나를 들고 다님. 모두 동기, 에러는 `Result<_, String>`.

- 경로: `claude_dir() default_projects_dir() accounts_root_dir() app_dir()`(마이그레이션 포함), `*_file()`
- config: `AppConfig{terminal_theme, log_dir, claude_verbose, skip_permissions}` `.verbose() .skip_permissions()`(기본 true); `load_config save_config set_terminal_theme set_claude_verbose set_skip_permissions`
- 로그: `default_log_dir resolve_log_dir set_log_dir(Option<String>)->String clear_logs()->u32 new_log_file_path(terminal_id)`
- native.json: `load_native<T>() save_native(&T) native_get(key) native_set(key, Value)`(Null=삭제)
- 라벨: `load_labels save_labels labels_for_session set_labels(sid, Vec)`, `load_project_labels set_project_label(folder, label)`, `load_session_titles set_session_title`, `get_favorite_sessions set_session_favorite(sid,bool) toggle_session_favorite`, `metadata_paths export_metadata_to(&Path) import_metadata_from(&Path)`
- 계정: `Account{name, config_dir, alias, email, subscription, org_name, logged_in}` `.is_default() .display_name()`; `load_accounts add_account(name, alias, dir) remove_account set_account_alias`, `account_claude_root account_projects_dir all_projects_dirs`, `load_label_account_map set_label_account_mapping(label, Option)`, `load_session_account_map set_session_account_mapping(sid, Option)`, `resolve_account_name(sid, labels, accounts)` / `resolve_account_name_with(.., &smap, &lmap)` (순수), `resolve_launch_account(sid, explicit)->Account`, `refresh_account_info(name) refresh_all_accounts()`
- 세션: `SessionInfo{session_id, first_prompt, summary, message_count, created, modified, git_branch, project_path, project_folder, labels, custom_title, account_name}`, `scan_all_sessions() get_projects() delete_session(sid, folder, account) delete_project_sessions(folder, account)->u32`, `decode_folder_to_path`
- 사용량: `UsageTotals{input, output, cache_read, cache_write, messages}.total()`, `SessionUsage{session_id, model, totals, duration_min, first_ts, last_ts}`, `UsageReport{today, week, all_time, by_model_today, by_model_week, active_session}`; `UsageAggregator::new().aggregate(&paths, active) .session_usage(&paths, sid)`; `find_new_session_since(since_ms, project: Option<&str>)`
- OAuth: `OauthUsage{five_hour, seven_day, seven_day_sonnet, seven_day_scoped}` Q=`OauthQuota{utilization, resets_at}`, `AccountOauthUsage::new(&acc, usage, error)`; `oauth_round()->OauthRound{refreshed_accounts, accounts, per_account, cache_multi, default_usage}`, `restore_oauth_caches()->(Option<OauthUsage>, HashMap)`, `cached_usages_per_account(&map)`
- 실행: `find_claude()->ClaudeExe`, `build_claude_command(&exe, sid, model, skip, &acc)->ClaudeCommand{program, args, env, env_remove}`, `inherited_env_to_remove()`, `open_path_in_os(&Path)`
