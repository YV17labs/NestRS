import { Module } from '@nestjs/common';
import { DrizzleModule } from '@nestjs/drizzle';
import { drizzle } from 'drizzle-orm/node-postgres';
import { AppController } from './app.controller.js';
import { AppService } from './app.service.js';
import { ChirpsModule } from './chirps/chirps.module.js';
import { relations } from './db/relations.js';
import { HelloModule } from './hello/hello.module.js';

@Module({
  imports: [
    DrizzleModule.forRoot({
      drizzle,
      connection: {
        connectionString: process.env.DATABASE_URL!,
        max: Number(process.env.DATABASE_POOL_SIZE ?? 10),
      },
      relations,
    }),
    HelloModule,
    ChirpsModule,
  ],
  controllers: [AppController],
  providers: [AppService],
})
export class AppModule {}
