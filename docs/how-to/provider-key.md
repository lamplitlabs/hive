# Connect a provider with an API key

Give Hive a key from OpenAI, Google Gemini or one of eight other providers,
choose its models, and switch your agents over to it.

**Before you start**

- Hive is installed and the console opens at `http://127.0.0.1:8765`
  ([Install](../../README.md#install)).
- You have an account with the provider and can make an API key there. The
  provider bills that account for what your agents use.

GitHub Copilot needs no key:
[Set up your first project](first-project.md#2-connect-a-model-provider)
signs in to it. A provider you sign in to, and a model server of your own,
each have a guide: [Read more](#read-more) links them.

## 1. Open the wizard and pick the provider

In the console, open **Settings** and then **Harness**. In the block
**Model provider**, choose **Change provider**. While no provider is
connected, the button reads **Choose another provider**. A dialog opens at
its first step, **Provider**.

![The first step of the wizard, Choose a model provider: a search field, the providers you sign in to, and under Use an API key the first of the providers that take a key](images/console-provider-pick.webp)

The ten providers under **Use an API key** take a key and nothing else:

| Provider | Its name in a terminal | The link in step 2 goes to | The key field shows |
| --- | --- | --- | --- |
| OpenAI | `openai` | platform.openai.com | `sk-…` |
| Google Gemini | `gemini` | aistudio.google.com | `AIza…` |
| OpenRouter | `openrouter` | openrouter.ai | `sk-or-…` |
| Groq | `groq` | console.groq.com | `gsk_…` |
| Mistral | `mistral` | console.mistral.ai | `Paste the key` |
| DeepSeek | `deepseek` | platform.deepseek.com | `sk-…` |
| xAI Grok | `xai` | console.x.ai | `xai-…` |
| Together AI | `together` | together.ai | `Paste the key` |
| Fireworks AI | `fireworks` | fireworks.ai | `fw_…` |
| Cerebras | `cerebras` | cloud.cerebras.ai | `csk-…` |

Scroll to the provider, or type its name into **Search providers**. Choose
its card, then **Continue**.

Anthropic Claude takes a key too. It stands under **Sign in with an
account**, because it also offers a sign-in:
[Connect a provider by signing in](provider-sign-in.md#2-anthropic-claude)
has both ways.

## 2. Paste the key

The second step, **Connect**, names the provider in its heading. The
pictures of this guide show OpenAI.

![The Connect step for OpenAI: the empty field OpenAI API key, the link Get a key at platform.openai.com above it and the Connect button beside it](images/console-provider-key.webp)

1. Choose **Get a key at platform.openai.com**. The provider's page for
   keys opens in a new tab. Make a key there and copy it.
2. Paste it into **OpenAI API key**. The field shows dots in place of the
   key.
3. Choose **Connect**. Hive checks the key with the provider before it
   keeps it. The step then says **Connected. With a pasted key ending in**
   and the key's last four characters.
4. Choose **Continue**.

For OpenAI, Google Gemini and OpenRouter the step catches a key that
plainly belongs elsewhere before it is sent. It says so under the field,
for example **That key is for another provider. OpenAI keys start with
sk-.** When the provider turns a key down, what went wrong stands under
the field in red: paste a valid key and choose **Connect** again.

**Use a different address** is for a gateway or a proxy in front of the
provider. Leave it closed to use the provider's own address.

## 3. Choose the models

![The Models step for OpenAI: a Main model and a Light model, each picked from the provider's own list](images/console-provider-models.webp)

The **Models** step says how many models the provider offers this key, and
has two lists:

- **Main model** does the coding work. Hive proposes the provider's
  default model, or the first of the list when the provider names none.
- **Light model** plans, answers and votes, and a cheaper model here saves
  money. Hive proposes a smaller model when the list has one by a
  well-known name, and **Same as the main model** when it has none.

Keep them or pick others. **Type a model id** takes an id the lists do not
show. Choose **Continue**.

## 4. Review and switch

![The Review step: the provider, the last four characters of the key, the two models, and the button Switch to OpenAI](images/console-provider-review.webp)

The last step, **Review**, shows what you chose under the words **Nothing
has changed yet.** Choose **Switch to OpenAI**. New runs use the provider
from then on, and runs that have started finish on the old one. The dialog
ends with **Agents now use OpenAI**. Choose **Done**.

Two things the step may add:

- When a **Measuring model** or an **Ask model** is set and the new
  provider does not list it, the step says that it goes back to following
  the main model.
- When the provider you picked is the one in use already, the button reads
  **Save**.

## 5. The same from a terminal

Connect first and switch last, with the provider's name from the table in
step 1:

```bash
printf '%s' YOUR_KEY | hive harness login --provider openai --with-token
hive harness models --provider openai     # the model ids this key can use
hive settings set provider openai         # new runs use it from now on
hive settings set worker_model MODEL_ID   # an id from that list
hive settings set light_model MODEL_ID
```

The first line hands the key over on standard input. Typed like this it
also lands in your shell's history, which the console's field avoids. A
switch made this way leaves the model settings as they were, with the old
provider's ids, which is why the last two lines set them.

## Check that it worked

- In the console, **Settings**, **Harness** shows the provider with
  **Connected** in the block **Model provider**, and under its name **With
  a pasted key ending in** and four characters. The foot of the sidebar
  shows the provider and under it the main model.
- In a terminal:

  ```bash
  hive harness status    # the provider, who is signed in, the models and the limits in force
  ```

- After the next job, open it on **Runs**. **Technical details** has a
  **Model** row with the provider and the model the run used.

## When something goes wrong

- **Connect stays grey.** The field is empty, or the step has caught a key
  it will not send. The sentence under the field says which.
- **Continue stays grey on the Connect step.** The provider is not
  connected yet: paste a key and choose **Connect** first.
- **Runs end as Model provider error after a switch.** A model setting may
  hold an id the new provider does not have. A switch from a terminal
  keeps the old ids, and Hive does not check a typed id. Pick the models
  again under **Settings**, **Harness**, **Models**, where the lists come
  from the connected provider.
- **A run fails after you set an effort.** A model that does not take the
  field rejects the call. Leave **Main effort** and **Light effort** empty
  for such a model
  ([Choose a model for each kind of run](models.md#3-choose-a-model-for-each-kind-of-run)).
  Google Gemini is the exception: it ignores these settings.
- **Credits show a dash.** Hive records no cost with these providers, so
  the cap **Model credits per run** does not hold a run. The step and time
  budgets do ([Set the budgets](models.md#4-set-the-budgets)). What you
  are billed is in the provider's own account.

To take a key away again, `hive harness logout --provider openai` removes
it from this machine.

## Read more

- [Connect a provider by signing in](provider-sign-in.md): Anthropic
  Claude, GitHub Models and Azure OpenAI.
- [Use a model server of your own](provider-local.md): Ollama, LM Studio,
  vLLM, or any other server that speaks the OpenAI API.
- [Choose models and set budgets](models.md): a model for each kind of
  run, the limits of a job, and [where a key is
  kept](models.md#where-a-key-is-kept).
- [Other providers](../harness.md#other-providers): each provider's
  environment variables and its address setting.
