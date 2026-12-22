import { defineRelations } from 'drizzle-orm';
import * as schema from './schema.js';

export const relations = defineRelations(schema, (r) => ({
  chirps: {
    author: r.one.authors({
      from: r.chirps.author_id,
      to: r.authors.id,
    }),
  },
}));
