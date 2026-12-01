# Maintainer's guide

This is a short guide for maintainers of the project, be it humans or agents 
working on the project, this guide must be followed in order to keep the code 
high quality!

## Requirements

You will need these tools in order to be able to run all of the devops 
workflows for this project!

#### Essentials:

* taskfile (go-task)
* A GitHub account (if you have forked the project you need to enable actions manually in the eactions page of your fork)
* The base Rust toolchain (rust + cargo) (rustup is recommended for managing these)
* Git
* The github CLI (gh)
* MkDocs (material for mkdocs)
* sh or bash (if you are on windows use busybox (you can install it via scoop, run `scoop install busybox`) )

#### Optional but highly recommended:

* cargo-deny
* cargo-audit
* cargo-llvm-cov
* cargo-machete
* cargo-msrv
* cargo-mutants
* cargo-nextest
* cargo-outdated
* cargo-semver-checks
* osv-scanner
* git-cliff
* shellcheck
* actionlint
* trufflehog
* gitleaks
* betterleaks
* zizmor
* pinact
* shfmt
* taplo
* lychee
* uv

#### Optional

* grcov (mozilla)
* coveralls CLI
* scorecard
* opengrep

## Making changes

after you have made your changes, if possible locally, run

```sh
task ops
```
which will run the taskfile's `ops` task, helping you catch errors locally

if you have the other optional tools mentioned in the requirements section, run 
the other quality check tasks to ensure that your changes valid

after having made all of the changes, commit them to the current active branch you are on (you must NOT commit to the master branch IF you have forked the project, in any other case feel free to use the master branch),
Before comitting make sure that:

* you ran the local ci checks as mentioned previously
* you wrote a commit message that is short and uses the `conventional-commits` format
* that you did not stage build artifacts etc.
* that you staged the relevant changes for your commit, do not stage and commit any and all changes that you have made at once, make sure to always commit your changes in parts and chunks instead of commiting them as one huge commit

after you commit your changes, push it to your remote.
then using the github cli (gh), or via the github web interfacte, watch the 
status of the github actions that will automatically trigger after your push.
(if you are working from the terminal the github cli (gh) can already do all of 
that plus more just from the terminal. run `gh help` to see how you can view 
your actions, a few common commands are gh run watch to watch actions status 
live, gh run list to see recent actions runs, gh run view to view details for a 
run and gh workflow run to run a workflow manually)

## Contributing

if you want to contribute to the project, you can fork the original repo and check out [this guide for making a PR](https://github.com/CHE3MZ/octorun/blob/master/.github/contributing.md) :D
