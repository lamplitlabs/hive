# Connect a provider by signing in

Connect Anthropic Claude, GitHub Models or Azure OpenAI with a sign-in in
your browser, so that no key is copied. Each of them takes a key or a
token as well.

**Before you start**

- Hive is installed and the console opens at `http://127.0.0.1:8765`
  ([Install](../../README.md#install)).
- You have what the provider signs in with:
  - Anthropic Claude: an Anthropic Console account, and Anthropic's
    command-line tool `ant` on the machine Hive runs on (step 2 installs
    it).
  - GitHub Models: a GitHub account.
  - Azure OpenAI: the address of your Azure OpenAI resource, and a
    Microsoft account with the role **Cognitive Services OpenAI User** on
    that resource.

GitHub Copilot signs in the same way and is the default:
[Set up your first project](first-project.md#2-connect-a-model-provider)
covers it.

## 1. Open the wizard and pick the provider

In the console, open **Settings** and then **Harness**. In the block
**Model provider**, choose **Change provider**. While no provider is
connected, the button reads **Choose another provider**. The dialog opens
at its first step, **Provider**
([the picture of it](provider-key.md#1-open-the-wizard-and-pick-the-provider)).

The providers of this guide stand at the top, under **Sign in with an
account**. Choose the provider's card, then **Continue**. The second step,
**Connect**, has two tabs: **Sign in**, and beside it **API key**, or
**Token** for GitHub Models.

| Provider | Its name in a terminal | The sign-in | The other tab takes |
| --- | --- | --- | --- |
| Anthropic Claude | `anthropic` | a browser window, no code | an Anthropic Console API key |
| GitHub Models | `github-models` | a code to enter at GitHub | a GitHub token with the `models:read` scope |
| Azure OpenAI | `azure-openai` | a code to enter at Microsoft | the resource's key |

## 2. Anthropic Claude

![The Connect step for Anthropic Claude: the tabs Sign in and API key, the button Sign in with Anthropic, and the note that Hive runs Anthropic's own command-line tool](images/console-provider-anthropic.webp)

The sign-in is the Anthropic Console's own, run by Anthropic's
command-line tool. Hive keeps no token of it.

1. Install `ant` on the machine Hive runs on. On a Mac:

   ```bash
   brew install anthropics/tap/ant
   ```

   Elsewhere, take a release from `github.com/anthropics/anthropic-cli`.
2. Choose **Sign in with Anthropic**. A browser window opens on the
   machine Hive runs on, and the step says **Approve Hive in the browser
   window that just opened.**
3. In that window, pick your organization and workspace and approve. There
   is no code to type. The step notices by itself and says **Connected**.
4. Choose **Continue**.

When no window opened, choose **Didn't open? Open the sign-in page**.

What your agents use is billed to the Console organization and workspace
you signed in to, as with an API key from it.

**A key instead.** Choose the tab **API key**, then **Get a key at
console.anthropic.com**. Paste the key into **Anthropic Claude API key**
and choose **Connect**. Signing in removes a pasted key, and pasting a key
removes the sign-in.

**A Claude Pro or Max plan cannot be used.** Anthropic lets only its own
apps sign in with one. The step turns away a token that starts with
`sk-ant-oat`, which is what `claude setup-token` prints, before it is
sent.

## 3. GitHub Models

The sign-in is a short code that you enter at GitHub.

![The Connect step for GitHub Models after Sign in with GitHub: the code to enter, the buttons Copy code and Open GitHub, and the line Waiting for GitHub](images/console-provider-code.webp)

1. Choose **Sign in with GitHub**. A short code appears, as in the
   picture.
2. Choose **Copy code**, then **Open GitHub**. Enter the code there and
   approve.
3. The step notices by itself and says **Connected as** with your GitHub
   name.
4. Choose **Continue**.

**A token instead.** Choose the tab **Token**, then **Get a token at
github.com**. Make a personal access token with the `models:read` scope,
paste it into **GitHub Models token** and choose **Connect**.

## 4. Azure OpenAI

![The Connect step for Azure OpenAI: the field Resource address, which is required, the tabs Sign in and API key, and the button Sign in with Microsoft](images/console-provider-azure.webp)

1. Type your resource's address into **Resource address**, in this form:

   ```text
   https://<resource>.openai.azure.com/openai/v1
   ```

   The Azure portal shows it. Hive adds `/openai/v1` to an address that
   ends at the resource. **Continue** stays grey while the field is
   empty.
2. Choose **Sign in with Microsoft**. A short code appears, as it does
   for GitHub Models.
3. Choose **Copy code**, then **Open Microsoft**. Enter the code there and
   approve with an account that has the role **Cognitive Services OpenAI
   User** on the resource.
4. The step notices by itself and says **Connected as** with your account.
   Choose **Continue**.

The sign-in renews itself before it runs out.

**A key instead.** Choose the tab **API key**, paste the resource's key
into **Azure OpenAI API key** and choose **Connect**.

## 5. Choose the models and switch

The last two steps are the same for every provider.
[Connect a provider with an API key](provider-key.md#3-choose-the-models)
shows them: on **Models**, keep the **Main model** and the **Light model**
Hive proposes or pick others, then on **Review** choose **Switch to** and
the provider's name. New runs use the provider from then on.

## 6. The same from a terminal

```bash
hive harness login --provider github-models   # prints an address and a code to enter there
hive harness login --provider anthropic       # ant opens the browser; there is no code
hive harness models --provider github-models  # the model ids this sign-in can use
hive settings set provider github-models      # new runs use it from now on
```

Azure OpenAI needs its address before the sign-in:

```bash
hive settings set provider.azure-openai.base_url https://<resource>.openai.azure.com/openai/v1
hive harness login --provider azure-openai
hive settings set provider azure-openai
```

A key or a token goes in on standard input, as for every provider:
`printf '%s' YOUR_KEY | hive harness login --provider anthropic --with-token`.
A switch made in a terminal leaves the model settings as they were, with
the old provider's ids. Set `worker_model` and `light_model` next
([Choose a model for each kind of run](models.md#3-choose-a-model-for-each-kind-of-run)).

## Check that it worked

- In the console, **Settings**, **Harness** shows the provider with
  **Connected** in the block **Model provider**, and under its name the
  account it is signed in as. The foot of the sidebar shows the provider
  and under it the main model.
- In a terminal:

  ```bash
  hive harness status    # the provider, who is signed in, the models and the limits in force
  ```

- After the next job, open it on **Runs**. **Technical details** has a
  **Model** row with the provider and the model the run used.

## When something goes wrong

- **Sign in with Anthropic ends with an error.** `ant` may be missing on
  the machine Hive runs on. The step's fold **The sign-in needs
  Anthropic's command-line tool** says how to install it. Hive looks for
  it on the `PATH`, in `~/.local/bin`, `/opt/homebrew/bin` and
  `/usr/local/bin`, and where `HIVE_ANT_BIN` points. Or paste an API key
  instead.
- **The step says The sign-in timed out. Try again.** The code was not
  entered in time. Choose **Try again** for a new one.
- **The step says the sign-in was turned down.** The provider's page
  refused it, or you chose not to approve. Choose **Try again**.
- **Continue stays grey for Azure OpenAI.** **Resource address** is empty,
  or the provider is not connected yet.
- **The Microsoft sign-in works and runs still fail.** The account may
  lack the role **Cognitive Services OpenAI User** on the resource.
- **Microsoft does not take your account.** The sign-in is for a work or
  school account. For a personal account, or to name one tenant, set
  `provider.azure-openai.tenant` first ([Settings](../settings.md)).
- **The block Model provider says Sign-in expired.** Agents wait until you
  sign in again: choose **Sign in again**.
- **A GitHub token is refused before it is sent.** The step says **That's
  not a GitHub token. GitHub tokens start with gho_, ghp_ or
  github_pat_.**

A sign-in belongs to this machine. Another machine of yours signs in for
itself.

## Read more

- [Connect a provider with an API key](provider-key.md): OpenAI, Google
  Gemini and eight more, and the pictures of the **Models** and **Review**
  steps.
- [Use a model server of your own](provider-local.md): Ollama, LM Studio,
  vLLM, or any other server that speaks the OpenAI API.
- [Signing in with Anthropic](../harness.md#signing-in-with-anthropic):
  what `ant` keeps, what Hive keeps, and how signing out works.
- [Other providers](../harness.md#other-providers): the sign-ins of GitHub
  Models and Azure OpenAI, and each provider's environment variables.
- [Choose models and set budgets](models.md): a model for each kind of
  run, the limits of a job, and [where a key is
  kept](models.md#where-a-key-is-kept).
