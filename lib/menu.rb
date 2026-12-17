# frozen_string_literal: true

module Extras
  class Menu
    def initialize(boards)
      @boards = boards
    end

    def ask(question)
      print "#{question}  "
      $stdout.flush
      input = $stdin.gets&.strip
      exit if input.nil? || input.empty?
      input
    end

    def choose(label, entries, many: false)
      raise 'No matching options' if entries.empty?
      puts "\n#{label}"
      entries.each_with_index { |item, i| puts "  #{i + 1}. #{Extras.text(yield(item))}" }
      loop do
        input = ask(many ? 'Numbers separated by commas, or all:' : 'Number:')
        return entries if many && input == 'all'
        tokens = input.split(',', -1).map(&:strip)
        if (many || tokens.one?) && tokens.all? { |v| v.match?(/\A\d+\z/) && v.to_i.between?(1, entries.size) }
          picked = tokens.map { |v| entries[v.to_i - 1] }.uniq
          return many ? picked : picked.first
        end
        puts 'Choose from the numbered list.'
      end
    end

    def run
      puts 'Configure board  /  Personal settings only  /  Enter cancels'
      action = choose('What would you like to do?', %i[copy edit prompt]) do |item|
        { copy: 'Use another board as a template', edit: 'Edit work columns',
          prompt: 'Install or refresh Board Health & Remediation Review' }.fetch(item)
      end
      source = choose('Template board', @boards, &:name) if action == :copy
      targets = choose('Destination boards', @boards - [source], many: true, &:name)
      edits = targets.map { |board| Edit.new(board) }

      case action
      when :prompt
        edits.each(&:prompt)
      when :copy
        puts 'Copying automatic starts, context handoff and agent limits by exact column name.'
        puts 'Automatic starts may launch agents. Unmatched columns stay unchanged.'
        edits.each { |edit| edit.copy(source) }
      when :edit
        labels = targets.map { |b| b.columns.map { |c| c[:name] } }.reduce(:&)
        selected = choose('Shared work columns', labels, many: true) { |name| name }
        key = choose('Setting', FIELDS) do |field|
          { 'autoSpawn' => 'Start agents automatically', 'handoffContext' => 'Hand off context',
            'maxAgents' => 'Maximum simultaneous agents' }.fetch(field)
        end
        raw = if key == 'maxAgents'
                ask('Agent limit (positive number or unlimited):')
              else
                choose('Value', %w[true false]) { |v| v == 'true' ? 'On' : 'Off' }
              end
        value = Extras.setting(key, raw)
        edits.each { |edit| selected.each { |label| edit.set(label, key => value) } }
      end
      puts "\nPreview"
      Extras.finish(edits, interactive: true)
    end
  end
end
