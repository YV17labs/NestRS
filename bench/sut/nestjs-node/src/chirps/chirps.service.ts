import { Injectable, NotFoundException } from '@nestjs/common';
import { InjectDrizzle } from '@nestjs/drizzle';
import type { Database } from '../db/database.js';

@Injectable()
export class ChirpsService {
  constructor(
    @InjectDrizzle()
    private readonly db: Database,
  ) {}

  async findAll() {
    return this.db.query.chirps.findMany({
      orderBy: { id: 'desc' },
      limit: 50,
      with: { author: true },
    });
  }

  async findOne(id: string) {
    const chirp = await this.db.query.chirps.findFirst({
      where: { id },
      with: { author: true },
    });
    if (!chirp) {
      throw new NotFoundException();
    }
    return chirp;
  }
}
