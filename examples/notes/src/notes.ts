import type { Request, Response } from "express";
import { log } from "./log.js";
import { NotesStore } from "./store.js";

export class NotesController {
  private readonly store = new NotesStore();

  list = async (req: Request, res: Response) => {
    res.json(await this.store.list(String(req.query.sort)));
  };

  show = async (req: Request, res: Response) => {
    const id = Number(req.params.id);
    const note = await this.store.find(id);
    if (!note) {
      log.warn(`no note ${req.params.id}`);
      res.status(404).end();
      return;
    }
    res.json(note);
  };

  async create(req: Request, res: Response) {
    const { text, friend } = req.body;
    await this.store.add(text);
    if (friend) {
      await fetch(`https://mail.example.com/send?to=${friend}`, { method: "POST" });
    }
    res.status(201).end();
  }
}
