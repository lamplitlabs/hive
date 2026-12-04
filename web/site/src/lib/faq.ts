// The landing page's questions. The answers say only what the README and
// docs/ say; the page shows them and the FAQPage JSON-LD carries the same
// words. Backticks mark what the page sets as code; `plainAnswer` drops them.
//
// They are the questions a person has before installing that the page above
// them does not answer already (what it costs, whether it is safe, what
// leaves the machine), each in a few sentences: the long answer is one link
// away, in docs/faq.md and the page `more` names.

export type FaqEntry = {
  q: string;
  a: string;
  /** Where the long answer is. */
  more?: { label: string; href: string };
};

export const FAQS: readonly FaqEntry[] = [
  {
    q: "What is Hive?",
    a: "An open-source program that runs a team of coding agents on your own machine. You give a project a task in the console, a page in your browser that only your computer can open. The agents do the work in throwaway copies of the repository, and the result reaches you as a pull request that a review agent has read.",
  },
  {
    q: "How is it different from using one coding agent?",
    a: "One coding agent is one conversation: you ask, it works, you read the diff. Hive works that way too: a session is a conversation with one agent. Around it Hive adds a lead agent that splits a task into steps for several agents, a rule that nothing is delivered until the project's test command passes, when one is set, a review agent that reads every pull request Hive opens, work that runs on a schedule, a self-improvement loop under rules you write, and more machines when one is not enough.",
    more: { label: "Concepts", href: "/docs/concepts/" },
  },
  {
    q: "What does it cost?",
    a: "Hive itself costs nothing: it is open source under the MIT licence and there is nothing to subscribe to. What you pay for is what it uses in your name: the model calls, billed by your own provider, and a rented machine only if you set that up and approve the request. Settings bound the use: model calls per run, minutes per job, cost per run and jobs per day.",
    more: { label: "Choose models and set budgets", href: "/docs/how-to/models/" },
  },
  {
    q: "Which models does Hive work with?",
    a: "GitHub Copilot by default. OpenAI, Anthropic, Gemini and ten OpenAI-compatible vendors take an API key, and local servers such as Ollama, LM Studio and vLLM need none.",
    more: { label: "Providers and the harness", href: "/harness/" },
  },
  {
    q: "Does my code leave my machine?",
    a: "Parts of it do, to the services you chose. Each model call carries what the agent read, so that goes to your model provider; with a local model server it stays on your machine or your network. Finished branches are pushed to your git host, and package registries are asked for the release dates of dependencies. A job's own commands run with the network open and reach whatever they reach, and a session with an agent may search the web, which sends the search words to DuckDuckGo. Hive has no server of its own in between.",
    more: { label: "What leaves the machine", href: "/docs/security/#where-hive-runs-and-what-leaves-the-machine" },
  },
  {
    q: "Is it safe to let agents run commands on my machine?",
    a: "Treat a repository you point Hive at like code you would run yourself. An agent runs as your user in a throwaway copy of the repository, and no container or operating-system sandbox wraps a job. What holds an agent back is a set of rules: deny rules refuse some of a job's commands, such as one that starts with `git push` or names `~/.ssh/`, hard stops wait for your yes, and on GitHub the work is reviewed as a pull request before it merges. The rules catch a mistake; they are not a barrier.",
    more: { label: "Security notes", href: "/docs/security/#agents" },
  },
  {
    q: "What do I need to run it?",
    a: "macOS or Linux; on Windows, WSL. A model: a GitHub Copilot seat, an API key for another provider, or a local model server. To deliver work as pull requests: `git`, and the GitHub CLI (`gh`) logged in as a GitHub user who can see the repository.",
    more: { label: "Install Hive", href: "/install/" },
  },
  {
    q: "Does Hive run on Windows?",
    a: "Yes, inside WSL, the Linux that Windows runs. The install line is the same there, and the console opens in your Windows browser. Hive does not run work on Windows itself yet.",
    more: { label: "Run Hive on Windows", href: "/docs/how-to/windows/" },
  },
];

/** An answer as plain text, for the structured data. */
export function plainAnswer(a: string): string {
  return a.replace(/`/g, "");
}
