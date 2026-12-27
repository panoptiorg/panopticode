import pg from "pg";

const pool = new pg.Pool();

export class NotesStore {
  async list(sort: string) {
    const { rows } = await pool.query(`SELECT id, text FROM notes ORDER BY ${sort}`);
    return rows;
  }

  async find(id: number) {
    const { rows } = await pool.query("SELECT id, text FROM notes WHERE id = " + id);
    return rows[0];
  }

  async add(text: string) {
    await pool.query("INSERT INTO notes (text) VALUES ($1)", [text]);
  }
}
