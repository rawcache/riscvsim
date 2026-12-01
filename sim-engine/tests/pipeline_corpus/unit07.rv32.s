.data
buf: .space 8
.text
la x2, buf
addi x3, x0, 123
sw x3, 4(x2)
lw x4, 4(x2)
addi x5, x4, 1
