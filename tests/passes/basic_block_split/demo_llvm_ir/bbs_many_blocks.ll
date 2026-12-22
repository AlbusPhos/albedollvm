; 场景：内部块数安全阈值（skip_total_blocks = 512）验证样本。
; - giant：共 513 个基本块（entry + b1..b512），应整函数跳过；
; - normal：单个长基本块，应正常切分。

declare i32 @sink(i32)

define i32 @giant(i32 %x) {
entry:
  %g0 = add i32 %x, 1
  br label %b1
b1:
  br label %b2
b2:
  br label %b3
b3:
  br label %b4
b4:
  br label %b5
b5:
  br label %b6
b6:
  br label %b7
b7:
  br label %b8
b8:
  br label %b9
b9:
  br label %b10
b10:
  br label %b11
b11:
  br label %b12
b12:
  br label %b13
b13:
  br label %b14
b14:
  br label %b15
b15:
  br label %b16
b16:
  br label %b17
b17:
  br label %b18
b18:
  br label %b19
b19:
  br label %b20
b20:
  br label %b21
b21:
  br label %b22
b22:
  br label %b23
b23:
  br label %b24
b24:
  br label %b25
b25:
  br label %b26
b26:
  br label %b27
b27:
  br label %b28
b28:
  br label %b29
b29:
  br label %b30
b30:
  br label %b31
b31:
  br label %b32
b32:
  br label %b33
b33:
  br label %b34
b34:
  br label %b35
b35:
  br label %b36
b36:
  br label %b37
b37:
  br label %b38
b38:
  br label %b39
b39:
  br label %b40
b40:
  br label %b41
b41:
  br label %b42
b42:
  br label %b43
b43:
  br label %b44
b44:
  br label %b45
b45:
  br label %b46
b46:
  br label %b47
b47:
  br label %b48
b48:
  br label %b49
b49:
  br label %b50
b50:
  br label %b51
b51:
  br label %b52
b52:
  br label %b53
b53:
  br label %b54
b54:
  br label %b55
b55:
  br label %b56
b56:
  br label %b57
b57:
  br label %b58
b58:
  br label %b59
b59:
  br label %b60
b60:
  br label %b61
b61:
  br label %b62
b62:
  br label %b63
b63:
  br label %b64
b64:
  br label %b65
b65:
  br label %b66
b66:
  br label %b67
b67:
  br label %b68
b68:
  br label %b69
b69:
  br label %b70
b70:
  br label %b71
b71:
  br label %b72
b72:
  br label %b73
b73:
  br label %b74
b74:
  br label %b75
b75:
  br label %b76
b76:
  br label %b77
b77:
  br label %b78
b78:
  br label %b79
b79:
  br label %b80
b80:
  br label %b81
b81:
  br label %b82
b82:
  br label %b83
b83:
  br label %b84
b84:
  br label %b85
b85:
  br label %b86
b86:
  br label %b87
b87:
  br label %b88
b88:
  br label %b89
b89:
  br label %b90
b90:
  br label %b91
b91:
  br label %b92
b92:
  br label %b93
b93:
  br label %b94
b94:
  br label %b95
b95:
  br label %b96
b96:
  br label %b97
b97:
  br label %b98
b98:
  br label %b99
b99:
  br label %b100
b100:
  br label %b101
b101:
  br label %b102
b102:
  br label %b103
b103:
  br label %b104
b104:
  br label %b105
b105:
  br label %b106
b106:
  br label %b107
b107:
  br label %b108
b108:
  br label %b109
b109:
  br label %b110
b110:
  br label %b111
b111:
  br label %b112
b112:
  br label %b113
b113:
  br label %b114
b114:
  br label %b115
b115:
  br label %b116
b116:
  br label %b117
b117:
  br label %b118
b118:
  br label %b119
b119:
  br label %b120
b120:
  br label %b121
b121:
  br label %b122
b122:
  br label %b123
b123:
  br label %b124
b124:
  br label %b125
b125:
  br label %b126
b126:
  br label %b127
b127:
  br label %b128
b128:
  br label %b129
b129:
  br label %b130
b130:
  br label %b131
b131:
  br label %b132
b132:
  br label %b133
b133:
  br label %b134
b134:
  br label %b135
b135:
  br label %b136
b136:
  br label %b137
b137:
  br label %b138
b138:
  br label %b139
b139:
  br label %b140
b140:
  br label %b141
b141:
  br label %b142
b142:
  br label %b143
b143:
  br label %b144
b144:
  br label %b145
b145:
  br label %b146
b146:
  br label %b147
b147:
  br label %b148
b148:
  br label %b149
b149:
  br label %b150
b150:
  br label %b151
b151:
  br label %b152
b152:
  br label %b153
b153:
  br label %b154
b154:
  br label %b155
b155:
  br label %b156
b156:
  br label %b157
b157:
  br label %b158
b158:
  br label %b159
b159:
  br label %b160
b160:
  br label %b161
b161:
  br label %b162
b162:
  br label %b163
b163:
  br label %b164
b164:
  br label %b165
b165:
  br label %b166
b166:
  br label %b167
b167:
  br label %b168
b168:
  br label %b169
b169:
  br label %b170
b170:
  br label %b171
b171:
  br label %b172
b172:
  br label %b173
b173:
  br label %b174
b174:
  br label %b175
b175:
  br label %b176
b176:
  br label %b177
b177:
  br label %b178
b178:
  br label %b179
b179:
  br label %b180
b180:
  br label %b181
b181:
  br label %b182
b182:
  br label %b183
b183:
  br label %b184
b184:
  br label %b185
b185:
  br label %b186
b186:
  br label %b187
b187:
  br label %b188
b188:
  br label %b189
b189:
  br label %b190
b190:
  br label %b191
b191:
  br label %b192
b192:
  br label %b193
b193:
  br label %b194
b194:
  br label %b195
b195:
  br label %b196
b196:
  br label %b197
b197:
  br label %b198
b198:
  br label %b199
b199:
  br label %b200
b200:
  br label %b201
b201:
  br label %b202
b202:
  br label %b203
b203:
  br label %b204
b204:
  br label %b205
b205:
  br label %b206
b206:
  br label %b207
b207:
  br label %b208
b208:
  br label %b209
b209:
  br label %b210
b210:
  br label %b211
b211:
  br label %b212
b212:
  br label %b213
b213:
  br label %b214
b214:
  br label %b215
b215:
  br label %b216
b216:
  br label %b217
b217:
  br label %b218
b218:
  br label %b219
b219:
  br label %b220
b220:
  br label %b221
b221:
  br label %b222
b222:
  br label %b223
b223:
  br label %b224
b224:
  br label %b225
b225:
  br label %b226
b226:
  br label %b227
b227:
  br label %b228
b228:
  br label %b229
b229:
  br label %b230
b230:
  br label %b231
b231:
  br label %b232
b232:
  br label %b233
b233:
  br label %b234
b234:
  br label %b235
b235:
  br label %b236
b236:
  br label %b237
b237:
  br label %b238
b238:
  br label %b239
b239:
  br label %b240
b240:
  br label %b241
b241:
  br label %b242
b242:
  br label %b243
b243:
  br label %b244
b244:
  br label %b245
b245:
  br label %b246
b246:
  br label %b247
b247:
  br label %b248
b248:
  br label %b249
b249:
  br label %b250
b250:
  br label %b251
b251:
  br label %b252
b252:
  br label %b253
b253:
  br label %b254
b254:
  br label %b255
b255:
  br label %b256
b256:
  br label %b257
b257:
  br label %b258
b258:
  br label %b259
b259:
  br label %b260
b260:
  br label %b261
b261:
  br label %b262
b262:
  br label %b263
b263:
  br label %b264
b264:
  br label %b265
b265:
  br label %b266
b266:
  br label %b267
b267:
  br label %b268
b268:
  br label %b269
b269:
  br label %b270
b270:
  br label %b271
b271:
  br label %b272
b272:
  br label %b273
b273:
  br label %b274
b274:
  br label %b275
b275:
  br label %b276
b276:
  br label %b277
b277:
  br label %b278
b278:
  br label %b279
b279:
  br label %b280
b280:
  br label %b281
b281:
  br label %b282
b282:
  br label %b283
b283:
  br label %b284
b284:
  br label %b285
b285:
  br label %b286
b286:
  br label %b287
b287:
  br label %b288
b288:
  br label %b289
b289:
  br label %b290
b290:
  br label %b291
b291:
  br label %b292
b292:
  br label %b293
b293:
  br label %b294
b294:
  br label %b295
b295:
  br label %b296
b296:
  br label %b297
b297:
  br label %b298
b298:
  br label %b299
b299:
  br label %b300
b300:
  br label %b301
b301:
  br label %b302
b302:
  br label %b303
b303:
  br label %b304
b304:
  br label %b305
b305:
  br label %b306
b306:
  br label %b307
b307:
  br label %b308
b308:
  br label %b309
b309:
  br label %b310
b310:
  br label %b311
b311:
  br label %b312
b312:
  br label %b313
b313:
  br label %b314
b314:
  br label %b315
b315:
  br label %b316
b316:
  br label %b317
b317:
  br label %b318
b318:
  br label %b319
b319:
  br label %b320
b320:
  br label %b321
b321:
  br label %b322
b322:
  br label %b323
b323:
  br label %b324
b324:
  br label %b325
b325:
  br label %b326
b326:
  br label %b327
b327:
  br label %b328
b328:
  br label %b329
b329:
  br label %b330
b330:
  br label %b331
b331:
  br label %b332
b332:
  br label %b333
b333:
  br label %b334
b334:
  br label %b335
b335:
  br label %b336
b336:
  br label %b337
b337:
  br label %b338
b338:
  br label %b339
b339:
  br label %b340
b340:
  br label %b341
b341:
  br label %b342
b342:
  br label %b343
b343:
  br label %b344
b344:
  br label %b345
b345:
  br label %b346
b346:
  br label %b347
b347:
  br label %b348
b348:
  br label %b349
b349:
  br label %b350
b350:
  br label %b351
b351:
  br label %b352
b352:
  br label %b353
b353:
  br label %b354
b354:
  br label %b355
b355:
  br label %b356
b356:
  br label %b357
b357:
  br label %b358
b358:
  br label %b359
b359:
  br label %b360
b360:
  br label %b361
b361:
  br label %b362
b362:
  br label %b363
b363:
  br label %b364
b364:
  br label %b365
b365:
  br label %b366
b366:
  br label %b367
b367:
  br label %b368
b368:
  br label %b369
b369:
  br label %b370
b370:
  br label %b371
b371:
  br label %b372
b372:
  br label %b373
b373:
  br label %b374
b374:
  br label %b375
b375:
  br label %b376
b376:
  br label %b377
b377:
  br label %b378
b378:
  br label %b379
b379:
  br label %b380
b380:
  br label %b381
b381:
  br label %b382
b382:
  br label %b383
b383:
  br label %b384
b384:
  br label %b385
b385:
  br label %b386
b386:
  br label %b387
b387:
  br label %b388
b388:
  br label %b389
b389:
  br label %b390
b390:
  br label %b391
b391:
  br label %b392
b392:
  br label %b393
b393:
  br label %b394
b394:
  br label %b395
b395:
  br label %b396
b396:
  br label %b397
b397:
  br label %b398
b398:
  br label %b399
b399:
  br label %b400
b400:
  br label %b401
b401:
  br label %b402
b402:
  br label %b403
b403:
  br label %b404
b404:
  br label %b405
b405:
  br label %b406
b406:
  br label %b407
b407:
  br label %b408
b408:
  br label %b409
b409:
  br label %b410
b410:
  br label %b411
b411:
  br label %b412
b412:
  br label %b413
b413:
  br label %b414
b414:
  br label %b415
b415:
  br label %b416
b416:
  br label %b417
b417:
  br label %b418
b418:
  br label %b419
b419:
  br label %b420
b420:
  br label %b421
b421:
  br label %b422
b422:
  br label %b423
b423:
  br label %b424
b424:
  br label %b425
b425:
  br label %b426
b426:
  br label %b427
b427:
  br label %b428
b428:
  br label %b429
b429:
  br label %b430
b430:
  br label %b431
b431:
  br label %b432
b432:
  br label %b433
b433:
  br label %b434
b434:
  br label %b435
b435:
  br label %b436
b436:
  br label %b437
b437:
  br label %b438
b438:
  br label %b439
b439:
  br label %b440
b440:
  br label %b441
b441:
  br label %b442
b442:
  br label %b443
b443:
  br label %b444
b444:
  br label %b445
b445:
  br label %b446
b446:
  br label %b447
b447:
  br label %b448
b448:
  br label %b449
b449:
  br label %b450
b450:
  br label %b451
b451:
  br label %b452
b452:
  br label %b453
b453:
  br label %b454
b454:
  br label %b455
b455:
  br label %b456
b456:
  br label %b457
b457:
  br label %b458
b458:
  br label %b459
b459:
  br label %b460
b460:
  br label %b461
b461:
  br label %b462
b462:
  br label %b463
b463:
  br label %b464
b464:
  br label %b465
b465:
  br label %b466
b466:
  br label %b467
b467:
  br label %b468
b468:
  br label %b469
b469:
  br label %b470
b470:
  br label %b471
b471:
  br label %b472
b472:
  br label %b473
b473:
  br label %b474
b474:
  br label %b475
b475:
  br label %b476
b476:
  br label %b477
b477:
  br label %b478
b478:
  br label %b479
b479:
  br label %b480
b480:
  br label %b481
b481:
  br label %b482
b482:
  br label %b483
b483:
  br label %b484
b484:
  br label %b485
b485:
  br label %b486
b486:
  br label %b487
b487:
  br label %b488
b488:
  br label %b489
b489:
  br label %b490
b490:
  br label %b491
b491:
  br label %b492
b492:
  br label %b493
b493:
  br label %b494
b494:
  br label %b495
b495:
  br label %b496
b496:
  br label %b497
b497:
  br label %b498
b498:
  br label %b499
b499:
  br label %b500
b500:
  br label %b501
b501:
  br label %b502
b502:
  br label %b503
b503:
  br label %b504
b504:
  br label %b505
b505:
  br label %b506
b506:
  br label %b507
b507:
  br label %b508
b508:
  br label %b509
b509:
  br label %b510
b510:
  br label %b511
b511:
  br label %b512
b512:
  %t0 = add i32 %x, 2
  %t1 = mul i32 %t0, 3
  %t2 = xor i32 %t1, 7
  %t3 = shl i32 %t2, 1
  %t4 = lshr i32 %t3, 1
  %t5 = and i32 %t4, 65535
  %t6 = or i32 %t5, 16
  %t7 = sub i32 %t6, 3
  %t8 = mul i32 %t7, %t7
  %t9 = icmp ugt i32 %t8, 10
  %t10 = select i1 %t9, i32 %t8, i32 %x
  %t11 = call i32 @sink(i32 %t10)
  %t12 = add i32 %t11, %t8
  ret i32 %t12
}

define i32 @normal(i32 %x) {
entry:
  %a1 = add i32 %x, 1
  %a2 = mul i32 %a1, 3
  %a3 = xor i32 %a2, 305419896
  %a4 = shl i32 %a3, 2
  %a5 = lshr i32 %a4, 1
  %a6 = and i32 %a5, 65535
  %a7 = or i32 %a6, 16
  %a8 = sub i32 %a7, 7
  %a9 = mul i32 %a8, %a8
  %b1 = icmp ugt i32 %a9, 100
  %b2 = select i1 %b1, i32 %a9, i32 %x
  %c = call i32 @sink(i32 %b2)
  %d = add i32 %c, %a9
  ret i32 %d
}
