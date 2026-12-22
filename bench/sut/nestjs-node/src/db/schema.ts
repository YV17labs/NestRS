import { pgTable, text, timestamp, uuid } from 'drizzle-orm/pg-core';

export const authors = pgTable('authors', {
  id: uuid().primaryKey(),
  username: text().notNull(),
  created_at: timestamp({ withTimezone: true }).notNull().defaultNow(),
  updated_at: timestamp({ withTimezone: true }).notNull().defaultNow(),
});

export const chirps = pgTable('chirps', {
  id: uuid().primaryKey(),
  text: text().notNull(),
  author_id: uuid()
    .notNull()
    .references(() => authors.id),
  created_at: timestamp({ withTimezone: true }).notNull().defaultNow(),
  updated_at: timestamp({ withTimezone: true }).notNull().defaultNow(),
});
