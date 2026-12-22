import { Module } from '@nestjs/common';
import { ChirpsController } from './chirps.controller.js';
import { ChirpsService } from './chirps.service.js';

@Module({
  controllers: [ChirpsController],
  providers: [ChirpsService],
})
export class ChirpsModule {}
