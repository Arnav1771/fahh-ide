import { beforeEach, describe, expect, it, vi } from "vitest";

// An unknown `/word` in the panel may be one of the user's skills: handleInput asks the backend for the skill list and
// sends the line as a normal prompt when the word names a skill, and shows the plain error otherwise.
const calls: { cmd: string; args: unknown }[] = [];
let skillsReply: () => Promise<unknown> = async () => ({ skills: [], problems: [] });
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    if (cmd === "agent_skills") return skillsReply();
    return [];
  }),
}));

const { useAgentStore } = await import("./agentStore");
const { useFileStore } = await import("./fileStore");

const skill = (name: string) => ({ name, description: "d", source: "project (.fahh)" });
const errors = () => useAgentStore.getState().items.filter((i) => i.kind === "notice" && i.level === "error");

describe("an unknown /word that is a skill", () => {
  let send: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    useAgentStore.getState().newChat();
    calls.length = 0;
    send = vi.fn(async () => {});
    useAgentStore.setState({ send });
    useFileStore.setState({ root: "/ws" });
    skillsReply = async () => ({ skills: [skill("Review")], problems: [] });
  });

  it("is sent to the agent as typed (names match without regard to case)", async () => {
    await useAgentStore.getState().handleInput("/review the last commit");
    expect(calls).toEqual([{ cmd: "agent_skills", args: { workspace: "/ws" } }]);
    expect(send).toHaveBeenCalledWith("/review the last commit");
    expect(errors()).toEqual([]);
  });

  it("an unknown word that is no skill shows the error and sends nothing", async () => {
    await useAgentStore.getState().handleInput("/nope x");
    expect(send).not.toHaveBeenCalled();
    expect(errors()).toHaveLength(1);
  });

  it("when the skill list cannot be read, the plain error is shown", async () => {
    skillsReply = async () => {
      throw new Error("no workspace");
    };
    await useAgentStore.getState().handleInput("/review x");
    expect(send).not.toHaveBeenCalled();
    expect(errors()).toHaveLength(1);
  });

  it("with no folder open the skill list is not asked for", async () => {
    useFileStore.setState({ root: null });
    await useAgentStore.getState().handleInput("/review x");
    expect(calls).toEqual([]);
    expect(send).not.toHaveBeenCalled();
    expect(errors()).toHaveLength(1);
  });

  it("a plain prompt is sent without a skill lookup", async () => {
    await useAgentStore.getState().handleInput("hello");
    expect(send).toHaveBeenCalledWith("hello");
    expect(calls).toEqual([]);
  });
});
