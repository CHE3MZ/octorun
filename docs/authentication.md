# Authentication

## Overview

octorun calls the GitHub API to create registration and removal tokens, list runners, and read the latest runner release. The runner and token calls need a token with permission to manage self-hosted runners at the selected scope.

## Token sources

octorun uses the first token it finds:

1. `-t` or `--token`.
2. `GH_TOKEN` or `GITHUB_TOKEN` for github.com.
3. `GH_ENTERPRISE_TOKEN` or `GITHUB_ENTERPRISE_TOKEN` for any other host.
4. `gh auth token`, with `--hostname` for other hosts.

Commands that need the API fail with `no GitHub token found` when none is available.

## Permissions

Classic personal access tokens need:

- `repo` for repository runners.
- `admin:org` for organization runners.
- `manage_runners:enterprise` for enterprise runners.

Fine-grained tokens need permission to manage self-hosted runners at the same level: `Administration` for a repository, or `Self-hosted runners` for an organization.

The automatic `GITHUB_TOKEN` in a GitHub Actions workflow is not enough. It cannot manage runners.

## GitHub CLI

The simplest setup is `gh auth login`. octorun then reuses the token from `gh auth token`. For GitHub Enterprise, sign in to that host:

```sh
gh auth login --hostname github.example.com
```

## Pre-supplied runner tokens

`create` and `temp` accept `--runner-token`, and `remove` accepts `--removal-token`. These skip the API call that creates the token. Registration and removal tokens expire after one hour.

## GitHub App tokens

Installation tokens from a GitHub App work with `-t`. They expire after one hour and can be revoked, which suits CI.

## Security

Prefer `gh auth login` or an environment variable over `-t`. A token passed on the command line can end up in shell history and is visible in the process list. Do not commit tokens to a repository.