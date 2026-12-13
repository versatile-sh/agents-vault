# Contributing to agents-vault

Thank you for helping. Build, test and run commands are in the [README](README.md). Open an issue before a large change, keep a pull request to one concern, and make sure the checks in the README pass locally.

By taking part you agree to the [Code of Conduct](CODE_OF_CONDUCT.md).

## Outside contributors

The maintainers listed in [CODEOWNERS](.github/CODEOWNERS) merge their own pull requests once `mise run check` is green and the change is proven; they do not review each other, and they use the short [template](.github/PULL_REQUEST_TEMPLATE.md). Everyone else follows these rules.

1. **Issue first.** Open an issue (bug or feature) and wait until a maintainer labels it `status: ready`. A pull request for an issue that is not `status: ready` is closed with a pointer back to the issue. Typo and docs-only fixes are exempt.
2. **Open the pull request** with the [outside template](.github/PULL_REQUEST_TEMPLATE/outside.md): add `?template=outside.md` to the compare URL. The `contributor-gate` check reads the body and fails when the `Closes #N` line, a section, the Contributor Licence Agreement line or the AI disclosure is missing, when it has more than two commits, or when the issue is not `status: ready`.
3. **Evidence.** The pull request states:
   - the intention: the problem, for whom, and what the change guarantees;
   - how the change was found: where you looked, why you looked there, the decision and the alternatives you rejected, with the numbers that rejected them;
   - proof: a test that fails before and passes after, and output identical to before except where intended. A change to how accounts, keys or limits are stored shows the test that covers the stored form;
   - an independent review done before opening, with its findings.
4. **Review.** A maintainer reviews before merge, and every comment is acted on or answered. A pull request without proof, or without a reply for 14 days after a maintainer asked for one, is closed; it can be reopened when the proof is there.
5. **Contributor Licence Agreement.** An outside pull request is merged only under the agreement in this file; the Contributor Licence Agreement line in the outside template is required.

### What needs an accepted issue first

Anything outside the table below changes through a normal pull request that follows the rules above. These areas change only when an accepted issue (`status: ready`) names them and says why; the `contributor-gate` check warns when a pull request touches one:

| Area | Why it is protected |
| --- | --- |
| `mise.toml` | The pinned toolchain and the check command |
| `NOTICE` | Third-party notices, including the harness icons |
| `LICENSE` | The licence text |
| `.github/` and `tools/` | Workflows, templates and ownership, and the gate scripts |

### AI assistance

Disclose any AI assistance in the pull request: the tool, which parts, and that you verified every line. You are responsible for everything you submit. The Intention and How this was found sections are written by you, not by a model; AI text anywhere else is marked as a quote block. A pull request that reads as autonomous or unreviewed AI output is closed, and repeated cases lose the right to contribute. Maintainer replies follow the shared [saved replies](https://github.com/versatile-sh/.github/blob/main/SAVED_REPLIES.md).

### Checks on the gate

`mise run pr-body:test` runs the tests of `tools/pr-body-check.sh`, the script behind the `contributor-gate` check.

## Security

Do not open a public issue for a vulnerability; follow [SECURITY.md](SECURITY.md).

## Contributor Licence Agreement

agents-vault is published under the GNU General Public License, version 3 or any later version, and Versatile also offers it under a commercial licence. Contributions are accepted only under the agreement below, so that every line can be offered under both.

**How you agree.** Your first pull request must contain this line in its description:

> I have read the agents-vault Contributor Licence Agreement in CONTRIBUTING.md and I agree to it.

A pull request from someone who has not agreed is not merged.

```text
agents-vault Individual Contributor Licence Agreement

By submitting a Contribution to agents-vault, You agree to the following.

1. Definitions. "You" is the person submitting the Contribution. "Versatile" is Versatile
   (versatile.sh). "Contribution" is any work of authorship You intentionally submit for
   inclusion in agents-vault.

2. Copyright licence. You keep ownership of Your Contribution. You grant Versatile a perpetual,
   worldwide, non-exclusive, royalty-free, irrevocable licence to reproduce, prepare derivative
   works of, publicly display, publicly perform, sublicense and distribute Your Contribution and
   such derivative works, under any licence terms, including terms other than those under which
   agents-vault is published, such as a commercial licence.

3. Patent licence. You grant Versatile and recipients of agents-vault a perpetual, worldwide,
   non-exclusive, royalty-free, irrevocable patent licence to make, use, sell and otherwise
   transfer Your Contribution, limited to patent claims You can license that are necessarily
   infringed by Your Contribution alone or combined with agents-vault.

4. Your statements. You are legally entitled to grant these licences. The Contribution is Your
   original work, or You have identified any third-party material in it together with its
   licence. If Your employer has rights to work You create, You have its permission to submit
   the Contribution, or it has waived those rights.

5. No obligation. Versatile is not required to use Your Contribution.

6. No warranty. Except as stated above, You provide the Contribution "as is".
```

Do not include code you cannot license this way, such as code under a licence that is not compatible with the GPL version 3.
