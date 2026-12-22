import { Controller, Get, Param, ParseUUIDPipe } from '@nestjs/common';
import { ChirpsService } from './chirps.service.js';

@Controller('chirps')
export class ChirpsController {
  constructor(private readonly chirpsService: ChirpsService) {}

  @Get()
  findAll() {
    return this.chirpsService.findAll();
  }

  @Get(':id')
  findOne(@Param('id', ParseUUIDPipe) id: string) {
    return this.chirpsService.findOne(id);
  }
}
