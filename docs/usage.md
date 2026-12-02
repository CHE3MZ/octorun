# CLI

## Format

### Format for commands

- name: the command's name
- context: `command`, or `subcommand` for another `COMMAND`
- desc: what it does
- notes: additional information

### Format for flags

- name: the flag's name
- context: `global`, or exclusive to a `COMMAND`
- desc: what it does
- notes: additional information

## Overview

### Commands

- name: `create`
  - context: `command`
  - desc: create and configure a new runner
  - notes: fails if the runner directory already exists, unless `--overwrite` is set.
- name: `remove`
  - context: `command`
  - desc: stop the runner, deregister it, and delete its directory
  - notes: a directory without a configuration script is deleted without deregistering.
- name: `start`
  - context: `command`
  - desc: start a preconfigured runner
  - notes: use `-i` to keep it in the foreground.
- name: `stop`
  - context: `command`
  - desc: stop a runner that octorun started
- name: `restart`
  - context: `command`
  - desc: stop a running runner and start it again
  - notes: `--if-running` leaves a stopped runner stopped.
- name: `monitor`
  - context: `command`
  - desc: follow the runner log until Ctrl+C
- name: `list`
  - context: `command`
  - desc: list the runners registered at the selected scope
  - notes: prints a table.
- name: `token`
  - context: `command`
  - desc: create a runner token and print it to stdout
  - notes: `--kind` selects `registration` (default) or `removal`.
- name: `temp`
  - context: `command`
  - desc: create a runner, run it in the foreground, then remove it
  - notes: `--ephemeral` runs one job and removes the runner when it exits.
- name: `help`
  - context: `command`
  - desc: print help for octorun or a command
  - notes: for example, `octorun help create`.

### Global flags

- name: `-v`, `--verbose`
  - context: `global`
  - desc: show debug logs
- name: `-D`, `--dry-run`
  - context: `global`
  - desc: preview the command without changing anything
  - notes: shown at the bottom of `--help`.
- name: `-n`, `--name <NAME>`
  - context: `global`
  - desc: runner name
  - notes: defaults to `actions-runner`.
- name: `-d`, `--dir <DIR>`
  - context: `global`
  - desc: directory that holds the runner
  - notes: defaults to the current directory.
- name: `-r`, `--repo <OWNER/REPO>`
  - context: `global`
  - desc: repository to use
  - notes: defaults to the current repository; accepts `HOST/OWNER/REPO` for GitHub Enterprise.
- name: `-t`, `--token <TOKEN>`
  - context: `global`
  - desc: GitHub API token
  - notes: defaults to the token found automatically; see [Authentication](https://raw.githubusercontent.com/CHE3MZ/octorun/master/docs/authentication.md).
- name: `-h`, `--help`
  - context: `global`
  - desc: print help
- name: `-V`, `--version`
  - context: `global`
  - desc: print the version

### Runner flags

Used by `create` and `temp`.

- name: `-o`, `--overwrite`
  - context: exclusive to `create` and `temp`
  - desc: replace an existing runner directory
- name: `-l`, `--location <LOCATION>`
  - context: exclusive to `create` and `temp`
  - desc: install from an archive URL, a local archive, or a directory
  - notes: skips the download of the latest release.
- name: `-p`, `--platform <PLATFORM>`
  - context: exclusive to `create` and `temp`
  - desc: runner platform
  - notes: defaults to the detected platform; values are `windows-amd64`, `windows-arm64`, `macos-amd64`, `macos-arm64`, `linux-amd64`, and `linux-arm64`.
- name: `--labels <LABELS>`
  - context: exclusive to `create` and `temp`
  - desc: comma separated extra labels
- name: `--runner-token <TOKEN>`
  - context: exclusive to `create` and `temp`
  - desc: registration token to use instead of asking the API
  - notes: the token expires after one hour.

### Scope flags

Used by `create`, `temp`, `remove`, `list`, and `token`.

- name: `--enterprise <ENTERPRISE>`
  - context: exclusive to `create`, `temp`, `remove`, `list`, and `token`
  - desc: manage runners at the enterprise level
- name: `--org <ORG>`
  - context: exclusive to `create`, `temp`, `remove`, `list`, and `token`
  - desc: manage runners at the organization level
  - notes: conflicts with `--enterprise`.

### Command flags

- name: `--no-configuration`
  - context: exclusive to `create`
  - desc: download the runner without registering or configuring it
- name: `--removal-token <TOKEN>`
  - context: exclusive to `remove`
  - desc: removal token to use instead of asking the API
  - notes: the token expires after one hour.
- name: `-i`, `--interactive`
  - context: exclusive to `start`
  - desc: stream the runner output and stay in the foreground until it stops
- name: `--if-running`
  - context: exclusive to `restart`
  - desc: only restart the runner if it is already running
- name: `--kind <KIND>`
  - context: exclusive to `token`
  - desc: token kind
  - notes: `registration` (default) or `removal`.
- name: `--ephemeral`
  - context: exclusive to `temp`
  - desc: run a single job, then remove the runner