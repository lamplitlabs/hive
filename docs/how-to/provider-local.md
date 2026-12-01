# Use a model server of your own

Point Hive at a model server on this computer (Ollama, LM Studio or vLLM),
or at any other server that speaks the OpenAI API, and switch your agents
over to it.

**Before you start**

- Hive is installed and the console opens at `http://127.0.0.1:8765`
  ([Install](../../README.md#install)).
- The server is running and has a model:
  - Ollama: `ollama serve`, and a model pulled, for example
    `ollama pull qwen3-coder`.
  - LM Studio: a model loaded and its local server turned on.
  - vLLM, a gateway or a proxy: its address, and its key if it asks for
    one.

## 1. Open the wizard and pick the server

In the console, open **Settings** and then **Harness**. In the block
**Model provider**, choose **Change provider**. While no provider is
connected, the button reads **Choose another provider**. The dialog opens
at its first step, **Provider**
([the picture of it](provider-key.md#1-open-the-wizard-and-pick-the-provider)).

Scroll down, or type a name into **Search providers**. The servers stand
under two headings:

| Heading | Server | Its name in a terminal | The address the next step starts with |
| --- | --- | --- | --- |
| **Run models on this computer** | Ollama | `ollama` | `http://127.0.0.1:11434/v1` |
| **Run models on this computer** | LM Studio | `lmstudio` | `http://127.0.0.1:1234/v1` |
| **Run models on this computer** | vLLM | `vllm` | `http://127.0.0.1:8000/v1` |
| **Something else** | Another OpenAI-compatible server | `custom` | none: you type it |

Choose the server's card, then **Continue**.

## 2. Check the connection to a local server

![The Connect step for Ollama: the server address it starts with, the button Check the connection, and beside it Reached it: 2 models available](images/console-provider-local.webp)

1. **Server address** holds the address a standard install listens on.
   Change it when your server listens elsewhere.
2. The step asks the server as it opens, and says **Reached it** and how
   many models the server has. After a change to the address, choose
   **Check the connection** to ask again.
3. Choose **Continue**.

These servers need no key. For one that asks for a key all the same, open
**My server needs a key**, paste it and choose **Connect**.

**Continue** does not wait for the server. Go on only once the step says
**Reached it**: without an answer the next step has no list to pick models
from.

## 3. Connect another OpenAI-compatible server

![The Connect step for another OpenAI-compatible server: the required field Address, the switch The server needs no key, and a key field with its Connect button](images/console-provider-custom.webp)

1. Type the server's address into **Address**, as it serves the OpenAI
   API:

   ```text
   https://<host>/v1
   ```

2. Then one of the two:
   - **The server takes a key.** Paste it into the key field and choose
     **Connect**. Hive checks it with the server before it keeps it.
   - **The server takes none.** Turn on **The server needs no key**, then
     choose **Check the connection**.
3. Choose **Continue**.

A server that wants its key in another header than
`Authorization: Bearer` gets it through the setting
`provider.custom.api_key_header`, for example `x-api-key`
([Settings](../settings.md)).

## 4. Choose the models and switch

The last two steps are the same for every provider.
[Connect a provider with an API key](provider-key.md#3-choose-the-models)
shows them. On **Models**, the lists hold the models as the server names
them: pick a **Main model** and a **Light model**. On **Review**, the row
**Connected** reads **No key needed** for a server without a key, and the
row **Address** shows where Hive will call. Choose **Switch to** and the
server's name. New runs use it from then on.

## 5. The same from a terminal

A local server needs only the switch:

```bash
hive settings set provider ollama
hive harness models --provider ollama     # the models the server has
hive settings set worker_model MODEL_ID   # a name from that list
```

Another address than the default goes into the server's own setting
first:

```bash
hive settings set provider.ollama.base_url http://127.0.0.1:11434/v1
```

Another OpenAI-compatible server is described by settings alone:

```bash
hive settings set provider.custom.base_url https://<host>/v1
printf '%s' YOUR_KEY | hive harness login --provider custom --with-token
hive settings set provider custom
```

For a server without a key, leave out the second line and run
`hive settings set provider.custom.no_key on`.

## Check that it worked

- In the console, **Settings**, **Harness** shows the server with
  **Connected** in the block **Model provider**. The foot of the sidebar
  shows the provider and under it the main model.
- In a terminal:

  ```bash
  hive harness status    # the provider, who is signed in, the models and the limits in force
  hive status            # its harness line ends with the local server's address
  ```

- After the next job, open it on **Runs**. **Technical details** has a
  **Model** row with the provider and the model the run used.

## When something goes wrong

- **The step says Hive couldn't reach the server.** The server is not
  running, or it listens elsewhere. For Ollama the step says to start it
  with `ollama serve` and pull a model. For LM Studio it says to open LM
  Studio, load a model and turn on its local server. Then choose **Check
  the connection** again, or correct the address.
- **The address is refused.** The step says **Enter a full address that
  starts with http:// or https://.**
- **The Models step says the model list didn't load.** The server did not
  answer. Go back, check the connection, and come forward again. **Type a
  model id** takes a name while the list is missing.
- **Continue stays grey for another OpenAI-compatible server.**
  **Address** is empty, or the server is not connected yet: paste its key
  and choose **Connect**, or turn on **The server needs no key**.
- **Credits show a dash.** Hive records no cost with these servers, so the
  cap **Model credits per run** does not hold a run. The step and time
  budgets do ([Set the budgets](models.md#4-set-the-budgets)).

## Read more

- [Connect a provider with an API key](provider-key.md): OpenAI, Google
  Gemini and eight more, and the pictures of the **Models** and **Review**
  steps.
- [Connect a provider by signing in](provider-sign-in.md): Anthropic
  Claude, GitHub Models and Azure OpenAI.
- [Other providers](../harness.md#other-providers): the environment
  variable that stands in for each address, and what a server that
  reports no context window means for a long run.
- [Choose models and set budgets](models.md): a model for each kind of
  run and the limits of a job.
